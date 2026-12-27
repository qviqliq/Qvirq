//! Подключает установленный Cloudflare WARP, чтобы кнопке VPN не требовалось ручных действий.
//! Регистрацию и согласие с условиями Cloudflare пользователь проходит сам, один раз.

use std::{
    net::{SocketAddr, TcpStream},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

use crate::proxy::WARP_PORT;

const NO_WINDOW: u32 = 0x0800_0000;

pub fn ready() -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], WARP_PORT));
    TcpStream::connect_timeout(&addr, Duration::from_millis(600)).is_ok()
}

fn cli() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"Cloudflare\Cloudflare WARP\warp-cli.exe");
    path.is_file().then_some(path)
}

pub fn start() -> Result<(), String> {
    let cli = cli().ok_or("Cloudflare WARP не установлен")?;
    let run = |args: &[&str]| -> Result<String, String> {
        let out = Command::new(&cli)
            .args(args)
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|e| format!("WARP не запускается: {e}"))?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if text.contains("Registration Missing") {
            return Err("WARP не зарегистрирован. Откройте приложение Cloudflare и примите условия".into());
        }
        if out.status.success() { Ok(text) } else { Err(format!("WARP: {}", text.trim())) }
    };
    let proxy_mode = run(&["settings"])?.contains("Mode: WarpProxy");
    if !proxy_mode {
        // Чужую настройку «весь компьютер через WARP» молча не отключаем.
        if run(&["status"])?.contains("Status update: Connected") {
            return Err("WARP включён для всего компьютера, браузер уже идёт через него".into());
        }
        run(&["mode", "proxy"])?;
    }
    run(&["connect"])?;
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(20) {
        if ready() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("WARP не подключился за 20 секунд".into())
}
