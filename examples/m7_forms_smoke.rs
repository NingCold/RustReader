//! Uses the application's sole PDF worker to fill, undo, print, save and reopen actual AcroForm widgets.
use rustreader::{
    editing::{
        EditAction, EditSnapshot, SaveTarget,
        forms::{FieldEdit, Value},
    },
    pdf::{
        output::{OutputEvent, OutputKind, OutputRequest, OutputResult},
        worker::{OpenRequest, PdfWorker, WorkerEvent},
    },
};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;
fn event(w: &PdfWorker) -> Result<WorkerEvent> {
    Ok(w.events.recv_timeout(Duration::from_secs(45))?)
}
fn state(w: &PdfWorker) -> Result<EditSnapshot> {
    loop {
        match event(w)? {
            WorkerEvent::EditReady { result, .. } => return Ok(result?),
            WorkerEvent::Unavailable(s) => return Err(s.into()),
            _ => {}
        }
    }
}
fn open(w: &PdfWorker, id: u64, p: &Path) -> Result<EditSnapshot> {
    w.open(OpenRequest {
        id,
        path: p.into(),
        password: None,
    });
    loop {
        match event(w)? {
            WorkerEvent::Opened { .. } => break,
            WorkerEvent::OpenFailed { message, .. } | WorkerEvent::Unavailable(message) => {
                return Err(message.into());
            }
            _ => {}
        }
    }
    w.requests().prepare_edit(id);
    state(w)
}
fn apply(w: &PdfWorker, id: u64, a: EditAction) -> Result<EditSnapshot> {
    w.requests().edit(id, a);
    state(w)
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let input = args.next().ok_or("expected fixture directory")?;
    let out = args.next().ok_or("expected output directory")?;
    fs::create_dir_all(&out)?;
    let w = PdfWorker::start(eframe::egui::Context::default());
    let r = w.requests();
    let last = open(&w, 1, &input.join("interactive.pdf"))?;
    assert!(last.forms.restriction.is_none(), "{:?}", last.forms);
    assert_eq!(last.forms.fields.len(), 5);
    let cases = [
        ("收件人", Value::Text("林晓 · RustReader 2026".into())),
        ("确认交付", Value::Check(true)),
        ("送达方式", Value::Pick(1)),
        ("复核结果", Value::Pick(1)),
        (
            "备注",
            Value::Text("第一行：交付样稿。\n第二行：本地留存。".into()),
        ),
    ];
    for (name, val) in &cases {
        let field = last.forms.fields.iter().find(|f| &f.name == name).unwrap();
        assert!(field.restriction.is_none(), "{field:?}");
        let snap = apply(
            &w,
            1,
            EditAction::Fill(FieldEdit {
                field: field.id,
                value: val.clone(),
            }),
        )?;
        assert_eq!(
            snap.forms
                .fields
                .iter()
                .find(|f| f.id == field.id)
                .unwrap()
                .value,
            *val,
            "{name}"
        );
    }
    let undo = apply(&w, 1, EditAction::Undo)?;
    assert_eq!(undo.forms.fields[4].value, Value::Text(String::new()));
    let redo = apply(&w, 1, EditAction::Redo)?;
    assert!(redo.can_undo);
    for annot in [true, false] {
        let handle = r.output(
            1,
            OutputRequest {
                pages: vec![0, 1],
                kind: OutputKind::Print {
                    dpi: 144,
                    annotations: annot,
                },
            },
        );
        loop {
            match handle.events.recv_timeout(Duration::from_secs(45))? {
                OutputEvent::Finished(s) => {
                    let OutputResult::Print(p) = s? else {
                        return Err("print result missing".into());
                    };
                    for pg in p.pages {
                        fs::copy(
                            pg.file,
                            out.join(format!("print-{annot}-{}.png", pg.page + 1)),
                        )?;
                    }
                    break;
                }
                OutputEvent::Progress { .. } => {}
            }
        }
    }
    let target = out.join("filled.pdf");
    r.save(
        1,
        SaveTarget::As {
            path: target.clone(),
            expected: None,
        },
    );
    loop {
        if let WorkerEvent::Saved { result, .. } = event(&w)? {
            assert_eq!(result?, target);
            break;
        }
    }
    let restored = open(&w, 2, &target)?;
    for (name, v) in cases {
        assert_eq!(
            restored
                .forms
                .fields
                .iter()
                .find(|f| f.name == name)
                .unwrap()
                .value,
            v
        )
    }
    for (i, name) in ["readonly", "script", "xfa", "dynamic"].iter().enumerate() {
        let id = 10 + i as u64;
        let s = open(&w, id, &input.join(format!("{name}.pdf")))?;
        assert!(s.forms.restriction.is_some() || s.forms.fields[0].restriction.is_some());
        assert!(
            apply(
                &w,
                id,
                EditAction::Fill(FieldEdit {
                    field: (5, 0),
                    value: Value::Text("must not save".into())
                })
            )
            .is_err()
        );
    }
    println!(
        "PASS: five fields filled, undo/redo, both print annotation options from unsaved revision, saved and reopened; four restricted fixtures refused."
    );
    Ok(())
}
