# assay

One test bench for every project. You change code; assay decides which tests can go red, runs the
cheapest proof first within a time budget, queues the rest in the background, refuses to burn test time
twice on the same code, and breaks your change on purpose to check that a test sees it.

Everything that decides is here, once: an improvement made for one project benefits all of them. What
differs between projects lives in ONE file at the project's root, `assay.conf`.

- Selection by change: covered paths declared in test headers, or the Cargo crate graph. When in doubt,
  everything.
- Time quota: green test seconds buy a pause (`ratio`), so the machine is not spent re-proving.
- Background queue: what does not fit the budget runs later, one test at a time, never lost.
- Automatic mutation: one added line is mutated; a test must go red.
- Budgets: a slow step is an alarm, not a wall.

Zero external crates. Linux, macOS and Windows. Every setting: [SETTINGS.md](SETTINGS.md). Capabilities and
their tests: [CONTRACT.md](CONTRACT.md).

## Contributing
`git config core.hooksPath .githooks` once per clone: commits are refused unless `crates/assay-gates`
(this repository passes its own `assay gates`) is green and the message is English.

## Shared gates
`assay gates`, run at the root of any repository: English text, no machine path, no real e-mail, no fleet IP,
no account name, no word of your private list (`PERSONAL_DATA_GUARD_TERMS_FILE`, a JSON `{"terms": [...]}` kept
outside the repository), no heavy program (a VM, a model server, a native build: the list is
`crates/assay-gates/heavy.txt`) started outside a memory door. Exit 0 clean, 1 findings, 2 could not measure.
`--skip a,b` judges every other gate, `--list` prints the gates. Typed exceptions: `.assay-gates`
(C21 of [CONTRACT.md](CONTRACT.md)).

## Copied code
`assay copies --ignore 'node_modules,target' src tests`: blocks copied from one file to another (Rust, shell,
PowerShell; 5 lines and 50 tokens by default), the same verdict as jscpd 4.3.0 with no Node, about 0.1 s for a
tree of 600 files. `--list` names each copy (C23 of [CONTRACT.md](CONTRACT.md)).

## Lock discipline
`assay locks`: every shell script of the repository against `.assay-locks`, the way a thread safety analysis
judges code against its declarations. `resource vm $VM_LOCK` names a shared resource's lock file(s),
`act vm exclusive kill "\$pid"` the lines that touch it, and `# needs-lock: vm exclusive` on a function, a `case`
arm or a whole script says its caller must hold the lock. Red: an act or a call without its lock (or shared where
exclusive is needed), a lock on an undeclared file, two locks taken in opposite orders, a wait without end.
"Look then act" (`flock -n FILE true`) holds nothing. Exit 0 clean, 1 findings, 2 cannot judge. The common gate
`lock-discipline` of `assay gates` runs the same judgement at every commit of every repository: a script that takes
a lock in a repository without `.assay-locks` is red (C32, C21 of
[CONTRACT.md](CONTRACT.md)).

## Declared reads
`assay reads <folder> <list> -- <program> [args...]` runs a test and lists the files of the folder it really opened, told by
the Linux kernel, with no slowdown. Compare it with what the test declares: an undeclared file is an old green waiting
to lie (C40 of [CONTRACT.md](CONTRACT.md)).

## Selection and room, asked by a project's scripts
`assay select <step> [--tree <tree>] [--mutated <file>] [--each]` reads changed paths on stdin and prints the step's choice on one line: a pre-commit asks
the bench's own selector, never a copy of it (C3). `assay lane count|frozen|verdict|slowest` gives a launcher playing tests on copies its decisions (C35); `assay make-room <facts>` answers what to stop when a build
needs memory (`stop-queue`, `stop-resource`) from facts the project's script read (`up live started queue bench
short`): the script does the acts, the decision is assay's (C33).

## Coding-agent hooks
`assay agent <pre|post|post-failure|stop|start> --harness claude|codex|gemini`, wired as the harness's hooks
(pre/post tool use on its shell tool, stop, session start). It refuses a test run again on code that has not
changed since it went green, and reports where a session lost its time (failures, replays, background waits),
cause by cause. Any harness: its answer format is a line of `crates/assay-agent/harnesses.txt`; the commands
that render a verdict are lines of `verdicts.txt` (C24 of [CONTRACT.md](CONTRACT.md)).

## License
MIT.
