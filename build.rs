use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/printing/PrintPreview.cs");
    println!("cargo:rerun-if-changed=src/printing/preview.manifest");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    println!("cargo:rerun-if-changed=assets/rustreader.ico");
    let icon =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("assets/rustreader.ico");
    let win32_icon = format!("/win32icon:{}", icon.display());
    build_version_resource();
    let compiler = PathBuf::from(env::var_os("SystemRoot").expect("Windows SystemRoot"))
        .join("Microsoft.NET/Framework64/v4.0.30319/csc.exe");
    let sources = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("src")
        .join("printing");
    let exe = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("RustReader.Print.exe");
    let status = Command::new(&compiler)
        .env_remove("LIB") // native SDK search paths do not apply to the managed compiler
        .args([
            "/nologo",
            "/target:winexe",
            "/platform:x64",
            "/optimize+",
            "/utf8output",
            "/codepage:65001",
            "/r:System.Windows.Forms.dll",
            "/r:System.Drawing.dll",
            "/r:System.Runtime.Serialization.dll",
            "/r:System.Management.dll",
        ])
        .arg(&win32_icon)
        .arg(format!(
            "/win32manifest:{}",
            sources.join("preview.manifest").display()
        ))
        .arg(format!("/out:{}", exe.display()))
        .arg(sources.join("PrintPreview.cs"))
        .status()
        .unwrap_or_else(|e| {
            panic!(
                "Windows 打印组件需要系统 .NET Framework 编译器 {}: {e}",
                compiler.display()
            )
        });
    assert!(status.success(), "Windows 打印组件编译失败");
    build_certificates(&compiler, &win32_icon);
}

fn build_version_resource() {
    let version = env!("CARGO_PKG_VERSION");
    let [major, minor, patch] = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
    ]
    .map(|part| part.parse::<u16>().expect("Windows 版本号每段须为 0–65535"));
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let source = out.join("rustreader-version.rc");
    let resource = out.join("rustreader-version.res");
    fs::write(
        &source,
        format!(
            r#"LANGUAGE 0x09, 0x01
1 ICON "assets/rustreader.ico"
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x00040004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "FileDescription", "RustReader\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "ProductName", "RustReader\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
        ),
    )
    .expect("无法写入 Windows 版本资源");
    let target = env::var("TARGET").expect("Cargo TARGET");
    let compiler = cc::windows_registry::find_tool(&target, "rc.exe")
        .expect("Windows 版本资源需要 Windows SDK 的 rc.exe");
    let status = compiler
        .to_command()
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg(&source)
        .status()
        .expect("无法启动 Windows 版本资源编译器");
    assert!(status.success(), "Windows 版本资源编译失败：{status}");
    println!("cargo:rustc-link-arg-bin=rustreader={}", resource.display());
}

fn build_certificates(compiler: &std::path::Path, win32_icon: &str) {
    let src = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("src/certificates");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for f in [
        "Cms.cs",
        "Picker.cs",
        "Program.cs",
        "OfflineTrust.cpp",
        "OfflinePolicy.h",
    ] {
        println!("cargo:rerun-if-changed={}", src.join(f).display());
    }
    let mut cmd = Command::new(compiler);
    cmd.env_remove("LIB")
        .args([
            "/nologo",
            "/target:exe",
            "/platform:x64",
            "/optimize+",
            "/utf8output",
            "/codepage:65001",
            "/r:System.Security.dll",
            "/r:System.Windows.Forms.dll",
            "/r:System.Drawing.dll",
            "/r:System.Runtime.Serialization.dll",
        ])
        .arg(win32_icon)
        .arg(format!("/out:{}", out.join("RustReader.Cms.exe").display()));
    for f in ["Cms.cs", "Picker.cs", "Program.cs"] {
        cmd.arg(src.join(f));
    }
    assert!(
        cmd.status()
            .expect("cannot launch certificate helper compiler")
            .success(),
        "Windows 证书组件编译失败"
    );
    // Use the supported SDK declarations and the target toolchain, not a
    // handwritten crypt32 interop ABI. No C++ runtime installation is required.
    let cc = cc::Build::new().cpp(true).get_compiler();
    assert!(cc.is_like_msvc(), "本项目 Windows x64 构建需要 MSVC");
    let result = cc
        .to_command()
        .current_dir(&out)
        .args(["/nologo", "/utf-8", "/EHsc", "/O2", "/MT", "/W4", "/WX"])
        .arg(src.join("OfflineTrust.cpp"))
        .arg("/Fe:RustReader.Trust.exe")
        .args(["/link", "/INCREMENTAL:NO", "Crypt32.lib"])
        .status();
    assert!(
        result
            .expect("cannot launch Windows SDK compiler")
            .success(),
        "Windows 离线验链组件编译失败"
    );
}
