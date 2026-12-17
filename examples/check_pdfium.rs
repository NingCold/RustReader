use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let library_path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("native/pdfium/8125/windows-x64/bin/pdfium.dll")
        });

    println!("PDFium DLL: {}", library_path.display());
    rustreader::pdf::verify_runtime(&library_path)?;
    println!("PDFium binding and document allocation succeeded (API target: 8125).");
    Ok(())
}
