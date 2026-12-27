// Значок и название, которые Windows показывает у самого файла.
fn main() {
    println!("cargo:rerun-if-changed=assets/qvirq.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/qvirq.ico");
    res.set("ProductName", "Qvirq");
    res.set("FileDescription", "Qvirq");
    res.compile().expect("ресурсы Windows");
}
