use crate::EditError;
use crate::editor::Filter;
use crate::position::Patch;
use crate::transaction::Transaction;

#[derive(Clone, Copy, Debug, Default)]
pub struct AutoIndent;

impl Filter for AutoIndent {
    fn filter(&self, transaction: &mut Transaction) -> Result<(), EditError> {
        let (before, doc) = (transaction.before(), transaction.doc());
        let patch: Patch = doc.edits_since(before);
        let mut indents = Vec::new();
        for edit in patch.edits() {
            if edit.new.len() != 1 || !doc.contains_str_at(edit.new.start, "\n") {
                continue;
            }
            let row = before.offset_to_point(edit.old.start).line;
            let start = before.line_range(row).start;
            let lead: String = before.text_for_range(start..edit.old.start).collect();
            let indent = &lead[..lead.len() - lead.trim_start_matches([' ', '\t']).len()];
            if !indent.is_empty() {
                indents.push((edit.new.end..edit.new.end, indent.to_owned()));
            }
        }
        transaction.edit(indents)
    }
}
