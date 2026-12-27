//! Локальный прокси на 127.0.0.1. Движок всегда ходит через него, поэтому VPN
//! переключается на лету. Если VPN включён и недоступен, трафик напрямую не идёт.

use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use url::Url;

pub const WARP_PORT: u16 = 40000;

#[derive(Clone, PartialEq, Debug)]
pub enum Upstream {
    Direct,
    Socks5 { host: String, port: u16, auth: Option<(String, String)> },
    Http { host: String, port: u16, auth: Option<(String, String)> },
}

impl Upstream {
    pub fn parse(mode: &str, custom: &str) -> Result<Self, String> {
        match mode {
            "off" => Ok(Self::Direct),
            "warp" => Ok(Self::Socks5 { host: "127.0.0.1".into(), port: WARP_PORT, auth: None }),
            _ => {
                let url = Url::parse(custom.trim()).map_err(|_| "Адрес вида socks5://логин:пароль@сервер:порт".to_string())?;
                let host = url.host_str().ok_or("Не указан сервер")?.trim_matches(['[', ']']).to_string();
                let auth = (!url.username().is_empty())
                    .then(|| (decode(url.username()), decode(url.password().unwrap_or(""))));
                match url.scheme() {
                    "socks5" | "socks5h" => Ok(Self::Socks5 { host, port: url.port().unwrap_or(1080), auth }),
                    "http" => Ok(Self::Http { host, port: url.port_or_known_default().unwrap_or(80), auth }),
                    _ => Err("Поддерживаются только socks5:// и http://".into()),
                }
            }
        }
    }
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Clone)]
pub struct Proxy {
    pub port: u16,
    upstream: Arc<RwLock<Upstream>>,
    live: Arc<Mutex<Vec<(u64, TcpStream)>>>,
}

impl Proxy {
    pub fn start(upstream: Upstream) -> io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let proxy = Self {
            port: listener.local_addr()?.port(),
            upstream: Arc::new(RwLock::new(upstream)),
            live: Arc::default(),
        };
        let this = proxy.clone();
        std::thread::spawn(move || {
            let mut next = 0u64;
            for client in listener.incoming().flatten() {
                next += 1;
                let (this, id) = (this.clone(), next);
                std::thread::spawn(move || {
                    let _ = this.serve(client, id);
                    this.live.lock().unwrap().retain(|(i, _)| *i != id);
                });
            }
        });
        Ok(proxy)
    }

    /// Старые соединения рвутся, чтобы они не продолжали идти прежним маршрутом.
    pub fn set(&self, upstream: Upstream) {
        *self.upstream.write().unwrap() = upstream;
        for (_, s) in self.live.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    fn serve(&self, mut client: TcpStream, id: u64) -> io::Result<()> {
        client.set_read_timeout(Some(Duration::from_secs(30)))?;
        let (head, rest) = read_head(&mut client)?;
        let text = String::from_utf8_lossy(&head).into_owned();
        let mut lines = text.split("\r\n");
        let mut first = lines.next().unwrap_or("").split(' ');
        let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
        let connect = method.eq_ignore_ascii_case("CONNECT");
        let upstream = self.upstream.read().unwrap().clone();

        let (host, port, path) = if connect {
            let (h, p) = target.rsplit_once(':').ok_or_else(|| bad("CONNECT без порта"))?;
            (h.trim_matches(['[', ']']).to_string(), p.parse().map_err(|_| bad("порт"))?, String::new())
        } else {
            let u = Url::parse(target).map_err(|_| bad("адрес"))?;
            let host = u.host_str().ok_or_else(|| bad("хост"))?.trim_matches(['[', ']']).to_string();
            (host, u.port_or_known_default().unwrap_or(80), u[url::Position::BeforePath..].to_string())
        };

        // Вышестоящий HTTP-прокси получает запрос целиком, остальные маршруты ведут прямо к сайту.
        let via_http = match &upstream {
            Upstream::Http { auth, .. } => Some(auth.clone()),
            _ => None,
        };
        let server = dial(&upstream, &host, port);
        let mut server = match server {
            Ok(s) => s,
            Err(e) => {
                let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                return Err(e);
            }
        };

        match via_http {
            Some(auth) => {
                let mut req = if connect {
                    format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n")
                } else {
                    format!("{method} {target} HTTP/1.1\r\n")
                };
                if !connect {
                    for l in lines.filter(|l| !l.is_empty() && !skip_header(l)) {
                        req += l;
                        req += "\r\n";
                    }
                    req += "Connection: close\r\n";
                }
                if let Some((u, p)) = auth {
                    req += &format!("Proxy-Authorization: Basic {}\r\n", BASE64_STANDARD.encode(format!("{u}:{p}")));
                }
                req += "\r\n";
                server.write_all(req.as_bytes())?;
            }
            None if connect => client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?,
            None => {
                let mut req = format!("{method} {path} HTTP/1.1\r\n");
                for l in lines.filter(|l| !l.is_empty() && !skip_header(l)) {
                    req += l;
                    req += "\r\n";
                }
                // Одно соединение — один запрос, иначе следующий может уйти не тому сайту.
                req += "Connection: close\r\n\r\n";
                server.write_all(req.as_bytes())?;
            }
        }
        server.write_all(&rest)?;

        client.set_read_timeout(None)?;
        server.set_read_timeout(None)?;
        {
            let mut live = self.live.lock().unwrap();
            live.push((id, client.try_clone()?));
            live.push((id, server.try_clone()?));
        }
        let (mut c2, mut s2) = (client.try_clone()?, server.try_clone()?);
        let up = std::thread::spawn(move || {
            let _ = io::copy(&mut c2, &mut s2);
            let _ = s2.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut server, &mut client);
        let _ = client.shutdown(Shutdown::Both);
        let _ = server.shutdown(Shutdown::Both);
        let _ = up.join();
        Ok(())
    }
}

fn skip_header(line: &str) -> bool {
    let name = line.split(':').next().unwrap_or("").to_ascii_lowercase();
    name == "proxy-connection" || name == "connection" || name == "proxy-authorization"
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

fn read_head(s: &mut TcpStream) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = s.read(&mut chunk)?;
        if n == 0 || buf.len() > 64 * 1024 {
            return Err(bad("нет заголовка"));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Ok((buf, rest));
        }
    }
}

fn tcp(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = bad("имя не найдено");
    for addr in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
            Ok(s) => return Ok(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn dial(upstream: &Upstream, host: &str, port: u16) -> io::Result<TcpStream> {
    match upstream {
        Upstream::Direct => match system_proxy() {
            // Если в Windows настроен свой прокси, без VPN идём через него, как обычный браузер.
            Some((ph, pp)) if !is_local(host) => {
                let mut s = tcp(&ph, pp)?;
                s.set_read_timeout(Some(Duration::from_secs(15)))?;
                write!(s, "CONNECT {0}:{port} HTTP/1.1\r\nHost: {0}:{port}\r\n\r\n", bracket(host))?;
                let (head, _) = read_head(&mut s)?;
                if head.split(|b| *b == b' ').nth(1) != Some(b"200") {
                    return Err(bad("системный прокси отказал"));
                }
                Ok(s)
            }
            _ => tcp(host, port),
        },
        Upstream::Http { host: ph, port: pp, .. } => tcp(ph, *pp),
        Upstream::Socks5 { host: ph, port: pp, auth } => {
            let mut s = tcp(ph, *pp)?;
            s.set_read_timeout(Some(Duration::from_secs(15)))?;
            socks5(&mut s, host, port, auth.as_ref())?;
            Ok(s)
        }
    }
}

fn bracket(host: &str) -> String {
    if host.contains(':') { format!("[{host}]") } else { host.to_string() }
}

fn is_local(host: &str) -> bool {
    host == "localhost" || host == "::1" || host.starts_with("127.") || host.starts_with("192.168.") || host.starts_with("10.")
}

/// Имя сайта передаётся прокси как есть, поэтому DNS-запросы тоже идут через VPN.
fn socks5(s: &mut TcpStream, host: &str, port: u16, auth: Option<&(String, String)>) -> io::Result<()> {
    s.write_all(if auth.is_some() { &[5, 2, 0, 2] } else { &[5, 1, 0] })?;
    let mut r = [0u8; 2];
    s.read_exact(&mut r)?;
    match (r, auth) {
        ([5, 0], _) => {}
        ([5, 2], Some((u, p))) if u.len() < 256 && p.len() < 256 => {
            let mut m = vec![1, u.len() as u8];
            m.extend_from_slice(u.as_bytes());
            m.push(p.len() as u8);
            m.extend_from_slice(p.as_bytes());
            s.write_all(&m)?;
            s.read_exact(&mut r)?;
            if r[1] != 0 {
                return Err(bad("прокси не принял логин или пароль"));
            }
        }
        _ => return Err(bad("прокси не принял способ входа")),
    }
    if host.len() > 255 {
        return Err(bad("слишком длинное имя"));
    }
    let mut m = vec![5, 1, 0, 3, host.len() as u8];
    m.extend_from_slice(host.as_bytes());
    m.extend_from_slice(&port.to_be_bytes());
    s.write_all(&m)?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head)?;
    if head[1] != 0 {
        return Err(bad("прокси не смог открыть сайт"));
    }
    let len = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut l = [0u8];
            s.read_exact(&mut l)?;
            l[0] as usize
        }
        _ => return Err(bad("ответ прокси")),
    };
    s.read_exact(&mut vec![0u8; len + 2])?;
    Ok(())
}

/// Системный прокси из настроек Windows (PAC-скрипты не поддерживаются).
fn system_proxy() -> Option<(String, u16)> {
    use windows::{Win32::System::Registry::*, core::{PCWSTR, w}};
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let read = |name: PCWSTR, flags: REG_ROUTINE_FLAGS, buf: &mut [u16]| -> Option<usize> {
        let mut len = (buf.len() * 2) as u32;
        let err = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, key, name, flags, None, Some(buf.as_mut_ptr().cast()), Some(&mut len))
        };
        err.is_ok().then_some(len as usize / 2)
    };
    let mut flag = [0u16; 2];
    read(w!("ProxyEnable"), RRF_RT_REG_DWORD, &mut flag)?;
    if flag[0] == 0 {
        return None;
    }
    let mut buf = [0u16; 512];
    let n = read(w!("ProxyServer"), RRF_RT_REG_SZ, &mut buf)?;
    let value = String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string();
    // Бывает "host:port" или "http=h:p;https=h:p;socks=h:p".
    let entry = if value.contains('=') {
        value.split(';').find_map(|p| p.strip_prefix("https=").or_else(|| p.strip_prefix("http=")))?.to_string()
    } else {
        value
    };
    let (h, p) = entry.trim_start_matches("http://").trim_end_matches('/').rsplit_once(':')?;
    Some((h.to_string(), p.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let _ = read_head(&mut s);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            }
        });
        port
    }

    /// Крошечный SOCKS5-сервер, который считает, что его попросили открыть.
    fn socks(seen: Arc<Mutex<Vec<String>>>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut h = [0u8; 3];
                s.read_exact(&mut h).unwrap();
                s.write_all(&[5, 0]).unwrap();
                let mut h = [0u8; 5];
                s.read_exact(&mut h).unwrap();
                let mut name = vec![0u8; h[4] as usize + 2];
                s.read_exact(&mut name).unwrap();
                let p = u16::from_be_bytes([name[name.len() - 2], name[name.len() - 1]]);
                seen.lock().unwrap().push(String::from_utf8_lossy(&name[..name.len() - 2]).into_owned());
                let mut t = TcpStream::connect(("127.0.0.1", p)).unwrap();
                s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
                let (mut s2, mut t2) = (s.try_clone().unwrap(), t.try_clone().unwrap());
                std::thread::spawn(move || io::copy(&mut s2, &mut t2));
                std::thread::spawn(move || {
                    let _ = io::copy(&mut t, &mut s);
                    let _ = s.shutdown(Shutdown::Write);
                });
            }
        });
        port
    }

    fn get(proxy: u16, url: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", proxy)).unwrap();
        write!(s, "GET {url} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn routes_through_socks_and_fails_closed() {
        let target = web();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let socks_port = socks(seen.clone());
        let proxy = Proxy::start(Upstream::Socks5 { host: "127.0.0.1".into(), port: socks_port, auth: None }).unwrap();
        assert!(get(proxy.port, &format!("http://site.invalid:{target}/")).ends_with("ok"));
        assert_eq!(seen.lock().unwrap().as_slice(), ["site.invalid"]);

        // VPN недоступен — ошибка, а не прямое соединение.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        proxy.set(Upstream::Socks5 { host: "127.0.0.1".into(), port: dead, auth: None });
        assert!(get(proxy.port, &format!("http://127.0.0.1:{target}/")).starts_with("HTTP/1.1 502"));

        proxy.set(Upstream::Direct);
        assert!(get(proxy.port, &format!("http://127.0.0.1:{target}/")).ends_with("ok"));
    }

    #[test]
    fn parses_addresses() {
        assert_eq!(
            Upstream::parse("custom", "socks5://u%40x:p@host.test:9"),
            Ok(Upstream::Socks5 { host: "host.test".into(), port: 9, auth: Some(("u@x".into(), "p".into())) })
        );
        assert!(Upstream::parse("custom", "ftp://a").is_err());
        assert!(Upstream::parse("custom", "").is_err());
    }
}
