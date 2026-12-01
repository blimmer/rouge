use crate::EditError;
use crate::document::Document;
use crate::id::ReplicaId;
use crate::line_ending::LineEnding;
use crate::sync::SyncBatch;
use crate::transaction::Transaction;

#[derive(Clone, Debug)]
pub struct Mirror {
    replica: ReplicaId,
    baseline: Document,
}

impl Mirror {
    pub fn new(doc: &Document, replica: ReplicaId) -> Self {
        Self {
            replica,
            baseline: doc.fork(replica),
        }
    }

    pub fn observe(&mut self, live: &Document, text: &str) -> Result<SyncBatch, EditError> {
        let text = LineEnding::normalize(text);
        if live.text().eq_str(&text) && self.holds_own_ops(live) {
            self.baseline = live.fork(self.replica);
            return Ok(SyncBatch::default());
        }
        let since = self.baseline.version().clone();
        let mut transaction = Transaction::new(self.baseline.clone());
        transaction.set_text(&text)?;
        self.baseline = transaction.into_document();
        Ok(self.baseline.ops_since(&since))
    }

    pub fn checkpoint(&mut self, written: &Document) {
        if self.holds_own_ops(written) {
            self.baseline = written.fork(self.replica);
        }
    }

    pub fn is_dirty(&self, live: &Document) -> bool {
        live.text() != self.baseline.text()
    }

    fn holds_own_ops(&self, doc: &Document) -> bool {
        doc.version().get(self.replica) == self.baseline.version().get(self.replica)
    }
}
