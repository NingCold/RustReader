//! Add explicit URI links to a COPY of the generated M1 fixture for native UI QA.
//! Usage: cargo run --example m2_link_fixture -- <generated-input.pdf> <new-output.pdf>
use lopdf::{Document, Object, dictionary};
use std::{fs::OpenOptions, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() != 2 {
        return Err("expected generated input PDF and a new output path".into());
    }
    let mut document = Document::load(&args[0])?;
    let page = *document.get_pages().get(&1).ok_or("fixture has no page")?;
    let mut links = Vec::new();
    for (uri, bottom) in [
        ("https://example.com/", 620),
        ("mailto:reader-test@example.com", 570),
    ] {
        let id = document.add_object(dictionary! {
            "Type"=>"Annot", "Subtype"=>"Link",
            "Rect"=>vec![48.into(),bottom.into(),320.into(),(bottom+30).into()],
            "Border"=>vec![0.into(),0.into(),1.into()],
            "A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal(uri)},
        });
        links.push(Object::Reference(id));
    }
    document.get_dictionary_mut(page)?.set("Annots", links);
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[1])?;
    document.save_to(&mut output)?;
    output.sync_all()?;
    println!("Created URI confirmation/protocol fixture; source unchanged.");
    Ok(())
}
