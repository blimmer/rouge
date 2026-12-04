# rouge-editor

`rouge-editor` is a document model for editors that many persons use at the same time. It has no user interface.

The crate keeps the text, the structure, the formats, the selections, and the undo history of a document. It also merges the edits of all persons. A central server is not necessary.

`rouge-core` connects this crate to the fields on the screen. Use `editable` and `editable_document` for this.

## Terms

- **Replica**: One copy of a document. Each person has one replica.
- **Block**: One line of the document, for example a paragraph or a heading.
- **Mark**: A format that applies to a range of text, for example bold.
- **Atom**: An inline object in the text, for example a mention.
- **Anchor**: A position that stays with a specified byte of text.
- **Snapshot**: A copy of the document at one moment. A snapshot cannot change.
- **View**: One cursor in a document.

## Goals

- **One model for code and for prose.** A source file with one block and a rich document with many blocks have the same type. Only the schema is different.
- **All replicas get the same result.** Each edit is an operation. A replica can apply the operations in any sequence. A replica can apply an operation more than one time. The result is always the same document.
- **Snapshots are fast.** A `Document` cannot change. The time to make a copy is constant. Thus undo, comparison, and display can each keep a copy.
- **Positions stay correct after edits.** A selection or a mark stays with its text when other persons type near it.

## Non-goals

- **Display, layout, and input.** `rouge-core` does these tasks.
- **Network transport.** The crate makes messages and reads messages. The host must send the bytes.
- **Storage.** You can encode a document as its operations. The crate has no file format and no storage layer.
- **Syntax colors.** Refer to `rouge-syntax`.

## The model

A document is one stream of text. The blocks are the lines of that stream. For example, the text of a document with two blocks is `"Title\nHello world"`. All offsets are byte offsets into this text.

The line break at the start of a block holds the kind, the depth, and the attributes of that block. A mark is a range between two anchors.

The structure and the formats are part of the text. They are not in a different tree. Thus the crate must merge only one data structure. To divide a paragraph is the same operation as to type a line break.

## Core types

| Type | Function |
|---|---|
| `Schema` | Gives the block kinds, the marks, and the atoms that a document can contain. It also gives the marks that each block kind permits. |
| `Document` | A snapshot. It contains the text, the blocks, the marks, and the operation log. |
| `BlockRef` | Shows one block: its identity, byte range, kind, attributes, and marks. |
| `Editor` | Owns a `Document` and changes it. It keeps the selection of each view, the undo history, and the cursors of other persons. |
| `Transaction` | A group of changes. `Editor::edit` applies all of them or none of them. |
| `Update` | The result of a change. It contains the document before the change, the document after the change, and a `Patch` of the text ranges that changed. |
| `Selection` | One or more ranges. The ends are byte offsets (`Selection<usize>`) or anchors (`Selection<Anchor>`). |
| `Anchor` | A position that stays with a specified byte. It moves when the text moves. |
| `Rope` | The text. It converts between byte offsets, line and column points, and UTF-16 points. |
| `ToOffset` | A position in a snapshot: a byte offset, a `Point`, a `Utf16Point`, or an `Anchor`. |
| `LineEnding` | The line break of a file on disk. The document always uses `"\n"`. |
| `Session` | Records the operations that one replica sent. It makes a `Message` for each new local change, and it answers other replicas that ask for operations. |
| `Mirror` | Connects the document to a copy that knows only plain text, for example a file on disk. |

## How to edit a document

1. Make a schema.
2. Make a document from nodes.
3. Attach a view to the editor.
4. Edit the document through the view.

An editor can have many views. All views of one editor use the same undo history.

```rust
use rouge_editor::{
    Document, Editor, KindSpec, Mark, MarkSpec, Node, ReplicaId, Schema, Selection, TextModel,
};

let mut schema = Schema::builder();
let bold = schema.mark(MarkSpec::new("bold"));
let heading = schema.kind(KindSpec::new("heading", TextModel::Text).split_into("paragraph"));
let paragraph = schema.kind(KindSpec::new("paragraph", TextModel::Text));

let doc = Document::new(
    ReplicaId::new(1),
    schema.build()?,
    [
        Node::new(heading).text("Title"),
        Node::new(paragraph).text("Hello world"),
    ],
)?;
assert_eq!(doc.text().to_string(), "Title\nHello world");

let mut editor = Editor::new(doc);
let view = editor.attach(Selection::caret(0))?;

let update = editor.edit(view, |tx| {
    tx.replace(6..11, "Howdy")?;
    tx.add_mark(6..11, Mark::new(bold))?;
    tx.select(Selection::caret(11));
    Ok(())
})?;
assert_eq!(update.document().text().to_string(), "Title\nHowdy world");

let body = editor.document().block_at(1).ok_or("no body")?;
assert_eq!(body.range(), 6..17);
assert_eq!(body.marks()[0].range, 0..5);

editor.undo(view);
assert_eq!(editor.document().text().to_string(), "Title\nHello world");
```

If the closure gives an error, the editor applies no changes.

`tx.edit(edits)` applies many replacements as one step. Each range refers to the text before the step, so you do not have to move the later ranges yourself. The ranges must not overlap. `tx.replace(range, text)` is a step with one replacement.

```rust
use rouge_editor::{Document, Editor, ReplicaId, Selection};
let mut editor = Editor::new(Document::source(ReplicaId::new(1), "one two"));
let view = editor.attach(Selection::caret(0))?;
editor.edit(view, |tx| tx.edit([(4..7, "2"), (0..3, "1")]))?;
assert_eq!(editor.document().text().to_string(), "1 2");
```

The editor also applies the schema. It refuses a mark that the block kind does not permit. It refuses text in a block that cannot contain text. In each case, the error is `EditError::InvalidStructure`.

For text without structure, use `Document::source(replica, "text")`. This function needs no schema and gives a document with one block.

### Structure is text

When you divide a block, the transaction adds a line break. The schema gives the kind of the new block in `split_into`. A line break in the text of `tx.edit` or `tx.replace` divides the block in the same way.

```rust
editor.edit(view, |tx| tx.split(3).map(|_| ()))?;
assert_eq!(editor.document().text().to_string(), "Tit\nle\nHello world");

let kinds: Vec<_> = editor.document().blocks().map(|block| block.kind()).collect();
assert_eq!(kinds, [heading, paragraph, paragraph]);
```

`Transaction` also has these functions: `join`, `insert_block`, `remove_block`, `move_block`, `retype`, `set_attr`, and `set_depth`.

`tx.set_text(text)` compares the old lines with the new lines and changes only the lines that are different. Thus the blocks, the marks, the anchors, and the cursors on the other lines stay correct. If the text is the same, it makes no operations. If there are very many small differences, it replaces one range from the first difference to the last.

```rust
use rouge_editor::{Document, Editor, ReplicaId, Selection};
let mut editor = Editor::new(Document::source(ReplicaId::new(1), "one\ntwo\nthree"));
let view = editor.attach(Selection::caret(0))?;
let last = editor.document().block_at(2).ok_or("no block")?.id();
editor.edit(view, |tx| tx.set_text("one\n2\nthree"))?;
assert_eq!(editor.document().block_at(2).ok_or("no block")?.id(), last);
```

### Filters

A `Filter` can change or refuse each local transaction before the editor applies it. Add one with `Editor::with_filter`. It can read `tx.before()` and `tx.doc()`. A selection that `tx.select` sets moves with the edits that come after it in the same transaction, filter edits included. The editor does not use filters for undo, redo, or remote operations. `AutoIndent` is a filter for code. When a transaction inserts only `"\n"`, it copies the spaces and tabs from the start of the line up to the line break. A caret after the line break moves after them. It cannot know if the person typed or pasted the line break.

```rust
use rouge_editor::{AutoIndent, Document, Editor, ReplicaId, Selection};
let mut editor = Editor::new(Document::source(ReplicaId::new(1), "  x")).with_filter(AutoIndent);
let view = editor.attach(Selection::caret(3))?;
editor.edit(view, |tx| tx.replace(3..3, "\n"))?;
assert_eq!(editor.document().text().to_string(), "  x\n  ");
```

### History

By default, each call to `Editor::edit` is one undo step. You can change this in the transaction:

- `tx.history(HistoryMode::Merge)` adds the change to the last undo step, if the same view made that step. Use this mode to make one undo step from many typed characters.
- `tx.history(HistoryMode::Skip)` keeps the change out of the history.

The history records only the local edits of this editor. Thus an undo cannot remove the work of a remote person.

`Update::transaction` gives the `TransactionId` of the undo step that holds the change. A merged change gives the identifier of the step that it joined. `Editor::rollback(id)` undoes that step and removes it from the history, but only if it is still the last step. Use it to cancel a composition from an input method.

`tx.checkpoint()` divides one transaction into two undo steps. The changes before the checkpoint are the first step, and the changes after it are the second step. A filter that turns typed text into a format can use a checkpoint. Then the first undo removes only the format and keeps the typed text.

### Marks while typing

The editor decides the marks of all text that a local transaction types. The marks of the anchors alone do not decide them.

- If the view has stored marks, the typed text gets exactly those marks.
- If the view has no stored marks, the typed text gets the marks of the character before it. A mark that is not inclusive continues only if the character after the text also has it. Text at the start of a block gets no marks.
- If the transaction adds or removes a mark on the typed text, the editor keeps that change.

The stored marks stay while the person types. They go when the caret moves for another reason. A line break keeps the marks of the line above it for the next typed text. `Editor::stored_marks(view)` gives `None` if the view has no stored marks.

`tx.toggle_mark(mark)` adds the mark to the selection, or removes it if all of the selected text already has it. With a caret, it changes only the stored marks, so the next typed text starts or stops the mark. `tx.toggle_kind(kind)` changes all selected blocks to that kind, or back to the default kind if all of them already have it. `Editor::active_marks(view)` and `Document::active_marks` give the marks of the whole selection, or the marks that the caret will type. `Document::common_kind(range)` gives the kind if all blocks in the range have the same kind.

```rust
let mut editor = Editor::new(Document::new(ReplicaId::new(1), schema, [Node::new(paragraph)])?);
let view = editor.attach(Selection::caret(0))?;
editor.edit(view, |tx| tx.toggle_mark(Mark::new(bold)))?;
editor.edit(view, |tx| {
    tx.replace(0..0, "loud")?;
    tx.select(Selection::caret(4));
    Ok(())
})?;
editor.edit(view, |tx| tx.toggle_mark(Mark::new(bold)))?;
editor.edit(view, |tx| {
    tx.replace(4..4, " quiet")?;
    tx.select(Selection::caret(10));
    Ok(())
})?;
let marks = editor.document().marks(0..10);
assert_eq!(marks[0].range, 0..4);
```

## Positions that move with the text

A byte offset is correct for only one snapshot. An `Anchor` identifies a byte by its identity. `anchor_before` stays with the byte before the position, and `anchor_after` stays with the byte after it. You can convert an anchor to an offset in any later snapshot.

```rust
use rouge_editor::{Document, Editor, ReplicaId, Selection};

let mut editor = Editor::new(Document::source(ReplicaId::new(1), "hello"));
let view = editor.attach(Selection::caret(0))?;

let end = editor.document().anchor_before(5);
editor.edit(view, |tx| tx.replace(0..0, ">> "))?;
assert_eq!(editor.document().resolve(end), 8);
editor.edit(view, |tx| tx.replace(end..end, "!"))?;
assert_eq!(editor.document().text().to_string(), ">> hello!");
```

An anchor is a `ToOffset`, as are a byte offset, a `Point`, and a `Utf16Point`. Each function that takes a position or a range takes any of these types. The `Document` functions that read the text do not give errors. They move a position to the nearest correct position:

- `offset_to_point` and `offset_to_utf16_point` convert a position to a line and a column.
- `clip_offset` converts a position to a byte offset on a character boundary.
- `line_range` and `line_len` give the bytes of one line.
- `text_for_range` gives the text of a range as chunks. `contains_str_at` compares the text at a position with a string.
- `marks` and `atoms` give offsets in the document. `BlockRef::marks` and `BlockRef::atoms` give offsets in the block.

`Document::edits_since(&before)` gives the changes after an earlier snapshot as a `Patch`. The type of the patch selects the unit of the ranges: `Patch<usize>` for bytes, `Patch<Point>` for lines and columns, or `Patch<Utf16Point>`.

The editor keeps the selection of each view as anchors. `Editor::selection` gives the selection as offsets.

The cursor of a remote person (`PeerPresence`) also uses anchors. Thus a remote cursor stays on the correct word when you type before it.

## How to synchronize replicas

Each replica has its own `ReplicaId`. To make a new replica, call `fork` on the same document.

A `Session` records the operations that the replica sent. `outgoing` gives only the new operations. `receive` applies the operations that arrive.

A new replica starts with `Document::empty` and the same schema. The first `outgoing` of a new session gives a `Message::Sync` with the `Version` of the replica. A session that gets a `Sync` from a different replica replies with the operations that the other replica does not have, or with nothing if there are none. If the other replica has operations that this replica does not have, it also sends a `Sync`. Thus one `Sync` repairs the two directions. A fork has all the operations, so its `Sync` gets no reply.

```rust
use rouge_editor::{Document, Editor, ReplicaId, Schema, Session};
let mut ada = Editor::new(Document::source(ReplicaId::new(1), "hello"));
let mut grace = Editor::new(Document::empty(ReplicaId::new(2), Schema::source()));
let (mut ada_session, mut grace_session) = (Session::new(&ada), Session::new(&grace));
for message in grace_session.outgoing(&grace, None) {
    ada_session.receive(&mut ada, message);
}
for message in ada_session.outgoing(&ada, None) {
    grace_session.receive(&mut grace, message);
}
assert_eq!(grace.document().text().to_string(), "hello");
```

```rust
use rouge_editor::{Document, Editor, ReplicaId, Selection, Session};

let base = Document::source(ReplicaId::new(1), "ab");
let mut ada = Editor::new(base.clone());
let mut grace = Editor::new(base.fork(ReplicaId::new(2)));
let (mut ada_session, mut grace_session) = (Session::new(&ada), Session::new(&grace));
let ada_view = ada.attach(Selection::caret(0))?;
let grace_view = grace.attach(Selection::caret(0))?;

ada.edit(ada_view, |tx| tx.replace(1..1, "X"))?;
grace.edit(grace_view, |tx| tx.replace(1..1, "Y"))?;

let from_ada = ada_session.outgoing(&ada, None);
let from_grace = grace_session.outgoing(&grace, None);
for message in from_ada {
    grace_session.receive(&mut grace, message);
}
for message in from_grace {
    ada_session.receive(&mut ada, message);
}
assert_eq!(
    ada.document().text().to_string(),
    grace.document().text().to_string(),
);
```

`Message::encode` converts a message to bytes. `Message::decode` converts bytes to a message. Use the transport that your host has.

To show your cursor to other persons, give a `PeerPresence` to `outgoing`. The session sends it only when it changes, or after a `Sync` from a different replica.

You can also synchronize without a session. `Document::ops_since(&version)` gives the operations, and `Editor::apply_remote(batch)` applies them.

Messages can arrive in the wrong sequence, and a message can arrive more than one time. An operation waits until the operations that it depends on arrive. The document ignores an operation that it already has.

If the transport can lose messages, call `Session::resync` when the connection starts again, when the transport reports a lost message, or when operations wait a long time for an earlier one. The next `outgoing` gives a new `Sync`.

## Text from outside the editor

A `Mirror` connects the document to a copy that knows only plain text, for example a file on disk. `Mirror::new(&doc, replica)` makes a mirror. It keeps a baseline, that is, the document as the external copy knows it, and it makes operations with its own `ReplicaId`. These are remote changes, so `undo` does not remove them.

- `observe(&live, text)` compares the baseline with the external text, as `set_text` does, and gives a `SyncBatch`. It changes `"\r\n"` and `"\r"` to `"\n"` first. Apply it with `Editor::apply_remote` and send it to the other replicas. If the text is the text that you wrote last, or the live text, the batch is empty.
- `checkpoint(&written)` makes the snapshot that you wrote the new baseline. It ignores a snapshot that does not contain all the operations of the mirror, so apply each batch from `observe` before you take the snapshot that you write.
- `is_dirty(&live)` tells if the live text is different from the baseline.
- Only one mirror can make operations with a given `ReplicaId`. Use a new `ReplicaId` for each connection, and never use a `ReplicaId` for two document histories, for example when a server starts again and makes a new document from the file.

```rust
use rouge_editor::{Document, Editor, Mirror, ReplicaId, Selection};
let mut editor = Editor::new(Document::source(ReplicaId::new(1), "one\ntwo"));
let view = editor.attach(Selection::caret(0))?;
let mut disk = Mirror::new(editor.document(), ReplicaId::new(100));
editor.edit(view, |tx| tx.replace(0..3, "ONE"))?;
editor.apply_remote(disk.observe(editor.document(), "one\nTWO")?);
assert_eq!(editor.document().text().to_string(), "ONE\nTWO");
disk.checkpoint(editor.document());
assert!(!disk.is_dirty(editor.document()));
```

## Line endings

The document uses only `"\n"` as a line break. `Document::source`, `Node::text`, `tx.edit`, and `Mirror::observe` change `"\r\n"` and `"\r"` to `"\n"`. `Document::source` records the line ending of the text in `Document::line_ending`. To write the file, use `doc.line_ending().apply(&text)`.

```rust
use rouge_editor::{Document, LineEnding, ReplicaId};
let doc = Document::source(ReplicaId::new(1), "one\r\ntwo");
assert_eq!(doc.text().to_string(), "one\ntwo");
assert_eq!(doc.line_ending(), LineEnding::Windows);
assert_eq!(doc.line_ending().apply("one\ntwo"), "one\r\ntwo");
```

## Internal design: the sum tree and the rope

An editor must frequently find a position. The position can be a byte offset, a line number, a UTF-16 column, or the identity of a byte. One data structure finds all of these.

### SumTree

A `SumTree` is a B-tree. Each node keeps a summary of all the items below it. `SumTree` is internal to the crate, but the design of the crate depends on it.

```rust
trait Item {
    type Summary: Summary;
    fn summary(&self) -> Self::Summary;
}

trait Summary {
    fn add_summary(&mut self, other: &Self);
}
```

Each item gives a summary of itself. You can add two summaries together. A leaf node contains some items and the sum of their summaries. An internal node contains child nodes and the sum of their summaries. Thus the summary of the root node describes the full collection.

To find an item, a cursor starts at the root node and does these steps:

1. It adds the summaries of the child nodes from left to right.
2. It stops at the child node where the sum becomes larger than the target.
3. It goes down into that child node.
4. It does steps 1 to 3 again until it gets to a leaf node.

The time for this search is O(log n). The caller selects the type of the target:

- A **dimension** is one value that the cursor calculates from the summaries. Examples are the number of bytes and the number of lines.
- A cursor can calculate many dimensions at the same time and search by one of them. For example, the cursor searches by line and counts bytes. Thus one search converts a line number to a byte offset.

Each node has a reference count. A node that two trees share does not change. An edit copies only the nodes between the root node and the changed leaf node. The old tree and the new tree share all other nodes. Thus a copy of any structure in the crate is one pointer copy.

The crate makes three structures from the `SumTree`:

| Structure | Item | The cursor can search by |
|---|---|---|
| `Rope` | A chunk of text | Byte offset, line and column, UTF-16 line and column |
| The text CRDT | A fragment (a sequence of bytes from one insert operation) | Visible offset, deleted offset, position in document sequence, version |
| `TreeMap` | A key and a value | Key (the summary is the largest key below the node) |

### Rope

A `Rope` is a `SumTree` of small chunks of text. A chunk contains a maximum of 128 bytes. In debug builds, the maximum is 16 bytes. Thus the tests use deep trees and many chunk boundaries.

A chunk keeps its text inline and three bit masks. Each mask has one bit for each byte:

- The first mask shows where each character starts.
- The second mask shows the characters that use two UTF-16 units.
- The third mask shows where each line break is.

To count characters, UTF-16 units, or lines in a chunk, the rope counts the bits in a mask. It does not read the text.

The summary of a chunk records its bytes, characters, UTF-16 units, and lines. To convert between coordinates, the rope does one search for the correct chunk. Then it does a small calculation in that chunk.

```rust
use rouge_editor::{Bias, Point, Rope, Utf16Point};

let mut rope = Rope::from("let x = 1;\nlet 🦀 = 2;\n");
assert_eq!(rope.len_bytes(), 25);
assert_eq!(rope.line_count(), 3);

assert_eq!(rope.offset_to_point(15)?, Point::new(1, 4));
assert_eq!(rope.point_to_offset(Point::new(1, 4))?, 15);
assert_eq!(rope.offset_to_utf16_point(19)?, Utf16Point::new(1, 6));
assert_eq!(rope.line_range(1)?, 11..24);

assert_eq!(rope.clip_offset(17, Bias::Left), 15);
assert_eq!(rope.slice(11..14)?.to_string(), "let");

let before = rope.clone();
rope.replace(4..5, "answer")?;
assert_eq!(rope.slice(..15)?.to_string(), "let answer = 1;");
assert_eq!(before.slice(..10)?.to_string(), "let x = 1;");
```

The example shows three properties:

- **Offsets are bytes.** The crab character uses four bytes and two UTF-16 units. Thus byte 19 is UTF-16 column 6. Some protocols count in UTF-16 units, for example the language server protocol.
- **A clip operation always gives a result.** Offset 17 is in the middle of the crab character. `clip_offset` moves the offset to the nearest character boundary on the side that the `Bias` gives.
- **A slice is a rope.** `slice` shares its chunks with the initial rope. After the edit, `before` still contains the old text.

`Document::text()` gives the rope of the visible text. `BlockRef::text()` gives a slice of that rope.

### How the document uses these structures

The text CRDT keeps a `SumTree` of fragments in document sequence. It also keeps two ropes: one for the visible text and one for the deleted text.

A fragment records the insert operation that made it. It also records if it is visible. The summary of a fragment counts the visible bytes and the deleted bytes independently.

- `anchor_before` and `anchor_after` search the fragment tree by visible offset. The result is the insert operation that owns the byte.
- `resolve` does the opposite. A `TreeMap` converts the identity of a byte to the position of its fragment in document sequence. A search for that position gives the current offset of the byte.

The summary of a fragment also contains the newest version below the node. Thus `Document::edits_since(&before)` does not go into a subtree that has no changes after that version.

## Why the design is correct

- **Each byte has an identity.** The operation that made a sequence of bytes gives the bytes their name. The name is an `OpId`: a replica and a counter. An insert operation records the byte that it follows. Thus, when two persons type at the same position, the document keeps the text of each person. All replicas put the text in the same sequence.
- **A delete operation hides text.** It does not remove the text. The deleted bytes stay in the stream, but they are not visible. Thus an anchor or an insert operation that refers to a deleted byte still has a position. When you undo a delete operation, the same bytes become visible again.
- **The last write to an attribute wins.** The kind and the attributes of a block are values on its line break. If two replicas write the same value at the same time, the operation with the larger identity wins.
- **A mark is an operation on a range between anchors.** The document applies the mark operations in sequence to calculate the visible ranges. For example, one person makes a range bold while a second person types in that range. On each replica, all the text in the range is bold.
- **All structures share nodes.** The text, the fragments, the attributes, and the operation log are sum trees. Two snapshots share the nodes that did not change. Thus the time for `Document::clone` is constant, and an `Update` can contain the old document and the new document.

## Tests

`rouge_editor::testing::LocalNetwork` is a network in memory for tests. It keeps the messages between replicas in a queue. A test can do these tasks:

- Set the latency of each replica.
- Disconnect a replica.
- Lose the messages to and from a replica with `drop_in_flight`.
- Move the time forward.

Thus a test can make sure that the replicas get the same result with delays and with network partitions. The result of the test is the same each time. `testing::Cluster` connects a `Peer` for each replica (an `Editor`, a view, and a `Session`) over a `LocalNetwork`. Its builder adds forks and empty replicas that join, and `settle` delivers messages until there are no more.
