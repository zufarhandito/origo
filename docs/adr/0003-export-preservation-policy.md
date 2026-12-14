# ADR-0003: conservative structural PDF export

Policy v7 (14 Desember 2026) extends safe structural export (Save As, Extract,
Optimize, Searchable, Split, PNG) to real-world PDFs from Microsoft Word, LaTeX,
Chrome, Adobe Acrobat, and third-party editors while preserving all genuine
security boundaries:
- **Recoverable QPDF input warnings (exit code 3)** (such as harmless `object has offset 0`
  or minor xref quirks) are accepted on input with explicit repair consent
  (`structure_repaired: true`), disabled byte-copy so QPDF rebuilds cleanly, and
  strict zero-warning validation (`qpdf --check` exit code `0`) enforced on every
  generated output PDF. Corrupted/unreadable PDFs (exit code `2`) remain blocked.
- **Benign real-world catalog & page attributes** (`/PageLabels`, `/PageLayout`,
  `/OutputIntents`, `/ViewerPreferences`, `/PieceInfo`, `/Extensions`, `/OCProperties`,
  passive `/OpenAction` destinations/GoTo, empty `/AcroForm` without `/XFA` or active
  `/SigFlags`, `/StructTreeRoot`/`/MarkInfo` stripped cleanly after `"Simpan tanpa tag"`
  consent, outline `/SE`, and passive ISO 32000-1 page attributes) are allowed with
  honest `metadata_loss`/`tags_loss` consent.
- **Ordinary hyperlinks & passive third-party annotations** (`/Link` with `/Dest`,
  `/S /URI`, or `/S /GoTo`, plus passive markup `/Highlight`, `/Underline`, `/StrikeOut`,
  `/Ink`, `/Text`, `/Popup`, `/FreeText`, `/Stamp`, shapes, `/Redact`) are validated
  and preserved alongside newly added Origo signatures/annotations.
- **Hard security blocks remain unchanged**: encrypted PDFs, cryptographic digital
  signatures (`/ByteRange`, `/Type /Sig`, `/FT /Sig`, `/Perms`, non-zero `/SigFlags`),
  active `/AcroForm` fields & `/XFA`, `/Widget`/`/FileAttachment`/media annotations,
  active scripts/actions (`/JavaScript`, `/JS`, `/AA`, `/Launch`, `/GoToR`, `/SubmitForm`,
  `/ImportData`, `/EmbeddedFiles`, `/RichMedia`), tampered Origo annotations, and
  unknown future catalog keys remain fail-closed.

Policy v6 (17 November 2026) extends the owned passive subset to visual signature
Stamp objects. Bounded RGBA assets/corners persist in model metadata; appearances
use image XObjects plus alpha soft masks. Actions and forged annotation subtypes
remain rejected. Output round-trip validation, snapshot/consent/no-overwrite remain
mandatory. Certificate-based signature PDFs keep the prior restrictions.


Policy v5 (17 November 2026): PDF Studio-owned Ink/Highlight annotations with bounded
v1 NM metadata, passive closed schema and validated geometry/style are accepted in
normal structural export. Inline and referenced objects are checked before exemption;
active actions/unknown keys remain rejected. Export regenerates vector appearances,
validates model round-trip, and disables whole-source copying when annotations differ
from the source baseline. This adds no generic third-party annotation editing or
signature support. The restrictions below remain except for this explicit subset.


Status: implemented in M3, 11 November 2026. This supersedes the M0-only deferral.

Policy v4 (15 November 2026): single-source selected-page Extract can omit tagged
accessibility structure after a dedicated explicit acknowledgement. The prompt
describes loss of tags/reading-order navigation and any detected bookmark/metadata
loss. Source PDF is unchanged; no output is published if the decision is declined.
This is intentional tag removal, not tag preservation/remapping or rasterization.

The QPDF job uses removeStructure. A subsequent JSON v2 patch on that exact staged
output removes StructParent/StructParents, structure-order Tabs and remaining catalog
StructTreeRoot/MarkInfo. Stream data is omitted from the update so existing streams
are preserved. Reinspect the rewritten output to reject residual references, then
perform ordinary QPDF/PDFium validation and non-clobber commit.

Passive Ink annotations are accepted only with a closed schema: finite geometry,
InkList strokes, known style/metadata fields and correct page ownership. No annotation
actions, extra appearances or unknown fields are allowed. Preserve Ink as annotation
objects on selected pages; annotations on unselected pages follow page selection.
Other annotations, active fields/XFA, encryption and signatures remain blocked.
Whole-source copy preserves all bytes and requires no loss consent. Tagged full
Save As/multi-source transformations retain the older restrictions.

References: [QPDF 12.4 structure removal](https://qpdf.readthedocs.io/en/12.4/cli.html),
[JSON updates and stream preservation](https://qpdf.readthedocs.io/en/12.4/json.html).

Policy v3 (15 November 2026): a complete, unmodified, single-source selected-page
Extract may copy the owned snapshot byte-for-byte. The immutable plan must contain
every original page exactly in source order with zero virtual rotation. This path
allows tags/StructParents/Tabs, viewer preferences and a verified empty AcroForm
dictionary containing only Fields, with no XFA or actual fields. Known active content,
signatures, encryption and other unsupported catalog features remain blocked.
QPDF structure checks, PDFium validation, source rechecks and non-clobber commit still
run. Metadata/bookmarks are preserved, so no loss acknowledgement is needed. Partial,
reordered, rotated, multi-source or full Save As plans retain the structural policy
below. This exception fixes extraction of a supplied one-page invoice while avoiding
any flattening, tag stripping or weakened transformation preservation claims.

Save As and selected-page Extract create a new PDF with pinned QPDF 12.4.2.
Use QPDFJob JSON with empty, consecutive source/page runs in workspace order and
relative rotations addressed by final output position. Supported page content and
resources stay PDF objects; there is no rasterization or image recompression.
The empty-document strategy avoids importing stale document-level references from
an arbitrary primary source. It does not establish universal preservation.

Preflight examines private copies of every referenced source. Require an unencrypted
input, clean QPDF checks (warnings/recovery are errors), recognized JSON v2 schema,
resolved catalog/page tree and agreement with the inspected page count/order.
Catalog/page dictionaries use conservative allowlists, with a depth-bounded page
tree and recursive inspection of returned object values for known unsafe features.
Block forms/XFA, signature markers, tags, page labels, annotations
and links, attachments, active/optional content and unknown complex constructs.
Viewing remains available independently of export compatibility. Do not decrypt,
flatten, strip signatures or pretend that unsupported features are preserved.

Ordinary trailer Info and catalog XMP metadata are detected, their references are
resolved and the user must explicitly acknowledge possible document-metadata loss.
Policy v2 also permits ordinary outlines only with explicit **Simpan tanpa bookmark**
consent. The output omits outlines/named destinations; there is no preservation/remapping
promise. Resolve and validate root/items, Parent/Prev/Next/First/Last links, local
page destinations, local GoTo actions and recognized legacy/name-tree destinations.
Match item identities against the QPDF outline summary. Bound graph depth and counts;
reject malformed/cyclic references, unknown fields and remote/JavaScript/chained actions.
Only fully validated outline/action objects bypass the general action blocker.
Catalog Names is allowed only for Dests; attachments and other namespaces still block.
PageMode is limited to UseOutlines/UseNone presentation hints.

The report has separate bookmark-loss and metadata-loss flags. If both are detected,
one prompt describes both. Save As and Extract each need a fresh decision.
Consent applies to the owned prepared plan/report, not a remembered global choice.
Declining drops that job's staging. Metadata preservation is not promised. The
catalog also permits Lang/Version without a promise of retaining those document hints.

Capture only referenced sources; deleted-source registry entries retained for Undo
cannot block the remaining plan. Check source size/mtime before/after copying and
before commit, and export from the private copies. This detects ordinary changes,
but is not cryptographic identity protection against size/mtime-preserving edits.

Write only inside an owned unique directory in the destination parent. Refuse all
existing destinations, including hardlinks/symlinks. Validate with clean QPDF checks
and PDFium page count, dimensions and rotation before flushing and persist_noclobber.
Windows tests cover an existing hardlink and a destination created during the job.
Failure/cancel cleans only owned staging. Crash-orphan recovery, universal crash
durability, a hostile-filesystem sandbox and Save-over-original remain outside M3.

QPDF uses hidden shell-free child processes, bounded output, cancellation and a
cumulative 120-second process-time budget. Kill/reap on timeout, overflow or cancel.
Do not publish raw diagnostics or paths in production logs. PDFium validation is
in-process and only cooperatively cancellable before/after its native call.

Only a committed full Save As receipt matching workspace instance and current
revision advances the saved baseline. Extract and stale results cannot mark current
edits saved. Saving retains source references and history; it does not rebase them
onto the generated file. Open/close now uses a desktop unsaved-change guard; see ../unsaved-changes.md.

Acceptance includes ordinary two-source edits, all 16 intrinsic/virtual rotations,
source text and sampled raster identity, metadata consent, structural unsafe fixtures,
recovery warnings, source changes, process failures and no-clobber cleanup. A synthetic
signature marker is a structural rejection test, not a cryptographic signature audit.
See [testing](../testing.md) and [implementation contract](../m3-safe-export-plan.md).

Reference: [QPDF 12.4 page selection](https://qpdf.readthedocs.io/en/12.4/cli.html#page-selection).
