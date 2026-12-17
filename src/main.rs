#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,rustreader=info".into()),
        )
        .with_target(false)
        .init();

    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-runtime")) {
        let result = rustreader::pdf::runtime_path()
            .map_err(|e| e.to_string())
            .and_then(|p| rustreader::pdf::verify_runtime(&p).map_err(|e| e.to_string()));
        if let Err(e) = result {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = rustreader::app::run() {
        tracing::error!(%error,"Could not start RustReader");
        rfd::MessageDialog::new()
            .set_title("RustReader 无法启动")
            .set_description(format!(
                "{error}\n\n请运行随包 Check-Health.ps1，并确认显卡驱动和 PDFium 文件完整。"
            ))
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    }
}
