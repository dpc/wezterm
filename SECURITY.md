# OSC5522 security and runtime boundaries

This fork implements OSC5522 inside WezTerm, not in a separate service.
Read [the user-facing clipboard documentation](docs/clipboard.md) for configuration
and [the protocol](https://sw.kovidgoyal.net/kitty/clipboard/) for wire semantics.

## Authority

Only a native Wayland GUI attached to a cancellation-capable local Linux PTY
advertises mode 5522. Ordinary `ssh` running inside that PTY is supported.
X11/macOS/Windows, serial/remote WezTerm mux domains, headless panes, and detached
GUI endpoints must not advertise this capability. Linux PTYs created while
`enable_wayland` is configured prepare cancellable I/O **before their first
reader syscall**. An X11 fallback or headless pane under that configuration also
uses poll-backed blocking I/O, but does not gain clipboard capability.

Ambient content reads and writes are denied by default. Listing MIME names is
prompt-free and never issues/renews a content grant. A real paste gesture retains
the exact native offer and all MIME names. Its random UTF-8 password is scoped
to the GUI attachment, pane, selection location and a 30-second lifetime.
The first admitted authorized read of an available format consumes it.
Missing/invalid credentials fall back to configured permissions, not to a
different grant. Ambient reads never resolve files named by clipboard bytes.

`enable_osc5522_file_paste` is default-off and separate from ambient permissions.
When enabled, an ordinary native paste gesture may resolve the exact retained
offer's `text/uri-list` (or GNOME copied-file metadata) on the workstation and
snapshot local regular-file bodies. Only `file:` URIs with empty/localhost
authority are accepted; queries, fragments, malformed escapes and NUL paths are
rejected. Ordinary symlinks are followed. Linux O_PATH pins the resolved object;
fstat must identify a regular file before procfs opens that same descriptor for
reading. Directories, devices, FIFOs and network URLs are not read, and cut never
deletes. File formats/extensions are not permission filters.
Pure non-file URI-lists preserve the native offer without file acquisition;
mixed file/non-file lists and non-file GNOME copied-file entries are rejected.

The private `application/vnd.tau.files-v1` offer carries exact opaque bodies and
basename-only metadata, never source paths or remote filesystem authority. SSH
and tmux carry those bytes normally. The aggregate bundle cap is currently
16MiB including framing, additionally constrained by the configured native read
limit; it matches Tau's current clipboard acquisition policy, not an OSC5522
protocol limit. No discretionary file-count cap is added. Any invalid file fails
the gesture as a whole, before an offer/grant is emitted.

These are bytes read during gesture acquisition, not an atomic filesystem
snapshot: files may change during a read. Native ownership/lifecycle revocation
still invalidates the retained offer. No ambient request or prompt-free MIME
listing creates this synthetic file-body offer. Subsequent authorized reads use
the captured body, not a later filesystem read.

Retaining a native offer is **not an immutable snapshot**: an owner can alter
its bytes. Never substitute a newer native offer for an admitted gesture read.
Owner replacement/clear revokes retained identity. Local publication cannot bind
the old object to a new generation while awaiting compositor confirmation.
Pinned SCTK0.19.2 omits its ordinary-selection NULL callback; our narrow dispatch
shim forwards that event after the toolkit updates its cache.

### Explicit voice gesture

The opt-in `RecordVoice` action requires the same file-paste setting and a
focused pane in mode 5522. The GUI runs the trusted local helper at the fixed
path `/run/current-system/sw/bin/wezterm-record-voice` with no arguments.
The helper determines the audio format and detects silence. To request a
graceful finish, the GUI sends one uppercase ASCII `F` byte on stdin. EOF is
not a finish request.

The GUI accepts output only if the helper exits successfully and writes
1–8,388,608 bytes to stdout. It treats the bytes as opaque and applies the
configured read limit to the output including TAUFILES framing. The GUI uses
one dedicated worker per process with a 65-second deadline. On cancellation
or timeout, it kills the helper's process group. The helper and its
descendants must stay in that group and handle GUI exit independently.

A recording has no native selection identity, so desktop ownership changes
do not affect it. Its grant starts after acquisition and uses the same
one-shot read, expiry, response budget and epoch checks as file paste.
Invoking the action again requests finish without changing the captured pane
or epoch. Lifecycle revocation still discards the recording, including after a
finish request.

### Explicit outbound file export

The private `write-file` / `write-file-data` / `write-file` response family
requires the existing write permission and a fresh, nonempty safe ID on every
packet. It is not activated by a MIME name in an ordinary write. Old forks drop
both new request types; no ordinary `wdata` fallback or permission widening is
permitted. Raw and file continuations cannot append to each other's transactions.
Metadata keys are exact: opener `type,id`, data `type,id,mime`, commit `type,id`.
Location, aliases, duplicate keys and unknown metadata are rejected.

Only one `application/vnd.tau.file-export-v1` body is accepted. Its TAUFILES
envelope has exactly one file, a UTF-8 basename of at most 255 bytes, an optional
ASCII MIME hint of at most 255 bytes, and an opaque body capped by
`osc5522_file_export_limit` (16MiB by default). The maximum envelope size is the
body limit plus 535 bytes, unlike the ingress aggregate cap. The opener snapshots
the limit for accumulation and staging; reloads affect only later transactions.
Zero allows only empty bodies. Configuration rejects caps whose envelope exceeds
the platform's allocation size. Parsing checks u64/usize conversion and header/body
addition before indexing. Excessive body/envelope sizes return EFBIG, distinct from
malformed envelopes (EINVAL).
Empty/dot/dotdot names, separators and control characters are rejected.
No supplied URI, source path, filename extension, or MIME hint grants local
filesystem authority. The hint does not select a handler or execute anything.

Four shared acquisition workers bound asynchronous staging. Files are created
exclusively as 0600 in private 0700 directories below a validated, same-user,
non-symlink `XDG_RUNTIME_DIR/wezterm-file-export-v1`. Missing/unsafe runtime
directories fail closed. A nonblocking filesystem lock bounds all cooperating
processes to 32 export directories, including pending
and crashed exports. Saturation returns EBUSY instead of evicting existing files.
With every export using the default cap, the directories retain at most 512MiB of
bodies; 128MiB caps allow 4GiB. Each export retains its admitted cap across configuration
changes, and cooperating processes can use different caps. Lowering the cap does
not evict old exports. Per-attachment assembly and up to four staging workers
retain envelope buffers; growing vectors may reserve extra capacity and temporarily
hold both old and new allocations during growth. Raising the cap increases these memory
costs independently of the read-response budget.
Failures before publication remove partial directories and release their slots.
Pending GUI publications retain a per-directory lease against the reaper and
must pass a monotonic expiry check before publication; a delayed callback cannot
publish an already-reaped path.
Filesystem calls are not forcibly interruptible; the ten-second worker deadline
and generation checks run between operations, never under the publication lock.

Under the existing commit lock, the GUI rechecks the captured generation, pane
activity, attachment and write permission before publishing locally generated URI-list,
GNOME copied-file and KDE copy metadata. DONE means staging and synchronous native
publication succeeded, **not** that a destination pasted the file or that the
compositor confirmed ownership. Lost replies/cancellation after publication leave
the outcome unknown. No live desktop clipboard is consulted during staging.

Staged paths have a **hard one-hour lifetime from creation, even while the
clipboard still references them**. Ownership loss does not shorten that lifetime:
clipboard managers may retain the URI. A running exporting process sweeps every
60 seconds, and each new export sweeps before admission. Entries surviving process
exit/crash remain counted and are cleaned on a later sweep/export or runtime
directory removal at logout; without a running process cleanup is not promised
at the one-hour instant. There is no indefinite clipboard-manager paste guarantee.

Pane/overlay changes, mode-off, resets, replacement, destruction and
disconnect revoke authority. Soft reset preserves the mode but revokes its work.
Capture the request/gesture epoch before queuing GUI work: stale work must never
adopt a new epoch. Native commit and revocation share a lock; release it and the
session lock before taking the terminal/output lock. Do not promise observation
of remote shell foreground-process changes; applications must disable before
handoff.

OS window focus changes do not revoke accepted clipboard work. A paste gesture must start in the focused active pane. It captures the exact
native offer synchronously, rather than looking up the current selection later. Its one-use,
time-limited grant and pending reads can finish across focus loss; native selection
replacement or clearing still revokes that offer. Fresh ambient reads require
configured read permission and a focused pane. Configured writes may start or
finish while the window is unfocused, but not from an inactive pane. Hard lifecycle
revocation cancels admitted work. Mode-off does not deny fresh writes allowed by
configuration.

## Bounds and errors

Writes assemble atomically, accept 64MiB, decode concatenated base64 per format,
share alias allocations, and drain failed transactions until a fresh `write`.
Read chunks independently encode at most 4096 bytes. Reads prebuffer before OK;
the configurable 64MiB aggregate default is a permission/resource policy, not a
protocol limit or Tau's separate 16MiB artifact limit. Policy denial is EPERM,
unavailable location ENOSYS, temporary acquisition failure EBUSY. Other native
read I/O failures have no defined wire status: no OK or invented error is sent;
the consumer times out. Diagnostics contain no clipboard data or credentials.

Per attachment: at most 64 queued GUI protocol requests of at most 128KiB, 64
response slots, and a configured read-limit payload budget including the
actively writing response. MIME/list metadata is capped at 64KiB and 1024 names.
Control responses/listings are separately bounded by response count. GUI request
overflow revokes the affected generation rather than dropping a write chunk and
committing a prefix. Response saturation can leave requests unanswered; it never
proves successful completion. Reserve an offer slot **before** accepting a
gesture or replacing its grant. No unsolicited EBUSY is synthesized for a gesture.

Native and gesture-file acquisition share at most 4 workers globally, each with its own configured
aggregate cap and a 10-second total deadline; these prebuffers are **additional**
to queued/active response memory. File acquisition uses the same existing deadline
across metadata and bodies, with checks between filesystem operations. A blocking
filesystem syscall (including a slow mounted filesystem) cannot be forcibly
interrupted: neither the deadline nor generation checks promise hard filesystem
cancellation.

Each attachment can retain one gesture file snapshot of at most 16MiB, **in
addition** to queued/active response memory. A replacement may temporarily hold
the old snapshot plus the one currently being built, until admission. Snapshot
inventory validity guards retain only the native identity, not bodies; queued
MIME listings cannot hide 64 full snapshots outside the payload budget. Revocation
of the attachment drops the session snapshot immediately; one weak expiry task
per attachment sleeps to the exact grant deadline, reaping expired snapshots
even when no request arrives; it stops when no grant remains. Native owner
changes invalidate authority immediately and release snapshots on reap.
Grant admission moves the snapshot into its read. Body response allocations
share the snapshot and remain subject to the existing response payload budget.
Retained bundle backing capacity equals its accounted length. During acquisition,
growth requests never exceed the bundle cap, but reallocation/compaction can
temporarily hold old and new backing allocations (up to twice that cap), in
addition to bounded metadata bytes/path objects and any previous session snapshot.

Native source transfer uses one poll-multiplexed
worker with 128 total queued/active pipes, a conservative 256MiB retained-payload
reference budget, and 10-second inactivity deadlines. Overload refuses the newest
native pipe with a diagnostic, **without clearing clipboard ownership**. Wayland
pipes have no error status: refused/failed transfers have an unavoidable
EOF/empty-data ambiguity for cooperative native consumers. Do not claim lossless
native overload handling. Own reads request formats sequentially, and all
admitted sender pipes progress independently. Normal input retains its pre-existing queue;
these bounds are not a claim that all terminal memory is bounded.

## Output and teardown

One writer orders protocol responses and terminal probes. Hold the shared native
writer mutex for each complete frame, including short writes. Generation checks
suppress not-yet-started frames. A started frame may finish after revocation;
accepted bytes cannot be retracted. Incomplete transactions have no DONE and must
not be published. An old asynchronous producer may enqueue later, but its captured
epoch prevents any bytes being emitted after a newer generation's response.

Live PTY backpressure has **no fatal timeout**. A blocked frame can remain pending
until the consumer resumes or the pane is actually closed. Kill/drop cancellation
must reach nonblocking poll loops independently of writer locks, including reader
clones. Hard transport teardown may truncate a frame; never append cleanup/input
to a failed partial stream. Real I/O failure latches all writer clones and emits
a fixed persistent pane notice; cancellation does not append EOT.

Explicit GUI `enqueue_input` acknowledges queueing, like ordinary terminal keys.
Public `Pane::writer`, mux `WriteToPane`, and Lua `pane:send_text` retain synchronous
write/flush/error semantics. Such synchronous calls can still block, including
Lua running on a GUI thread. Do not claim universal GUI nonblocking behavior.

## Verification

Tests cover pure protocol state, shared synthetic v2 wire frames, malformed and
fragmented parsing, real Unix PTY cancellation/reader parity, native byte pipes,
offer generations, and short-write/FIFO/budget behavior. The shared fixture file
is synthetic input, not a captured end-to-end execution. These tests do not
replace actual compositor clipboard ownership tests or a live
Wayland→SSH→tmux→application smoke test. No desktop activation is part of the
automated checks. See `docs/clipboard.md` for the manual checks.
