use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() < 3 {
        return Err("usage: m1_probe inspect|compat INPUT OUTPUT [PASSWORD]".into());
    }
    let input = PathBuf::from(&args[1]);
    let output = PathBuf::from(&args[2]);
    match args[0].to_str() {
        Some("inspect") => rustreader::pdf::validation::inspect(
            &input,
            &output,
            args.get(3).and_then(|password| password.to_str()),
        ),
        Some("compat") => rustreader::pdf::validation::compatibility(&input, &output),
        _ => Err("unknown probe operation".into()),
    }
}
