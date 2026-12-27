fn main() {
    println!("cargo:rerun-if-env-changed=QVIRQ_EXE");
    println!("cargo:rerun-if-changed={}", std::env::var("QVIRQ_EXE").expect("QVIRQ_EXE"));
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../assets/qvirq.ico");
    res.set("ProductName", "Qvirq");
    res.set("FileDescription", "Установка Qvirq");
    // Без манифеста Windows по слову setup в имени попросила бы права администратора.
    res.set_manifest(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
  </windowsSettings></application>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
</assembly>"#,
    );
    res.compile().expect("ресурсы Windows");
}
