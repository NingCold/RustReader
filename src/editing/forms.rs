//! Editable values are identified by the field object, not by a widget's position or a label.
pub type FieldId = (u32, u16);
#[derive(Debug, Clone, Default)]
pub struct FormState {
    pub fields: Vec<Field>,
    pub restriction: Option<String>,
}
#[derive(Debug, Clone)]
pub struct Field {
    pub id: FieldId,
    pub name: String,
    pub pages: Vec<usize>,
    pub kind: FieldKind,
    pub value: Value,
    pub restriction: Option<String>,
}
#[derive(Debug, Clone)]
pub enum FieldKind {
    Text { multiline: bool },
    Check,
    Radio(Vec<String>),
    Combo { labels: Vec<String>, editable: bool },
    Other,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Check(bool),
    Pick(usize),
    None,
}
#[derive(Debug, Clone)]
pub struct FieldEdit {
    pub field: FieldId,
    pub value: Value,
}
