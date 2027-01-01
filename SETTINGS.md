# assay.conf

The one file that differs between projects, at the repository root. Read WHOLE before anything runs: a
missing or malformed setting is a named refusal, never a default.

```text
# comment (also at the end of a line, outside quotes)
<name> <value...>            a project setting
step <name>                  opens a step; its settings follow until the next `step` (a state file name, e.g. `queued`, is refused: the step marker would overwrite it)
```

A list is split on whitespace; quote a word to keep a space or a `#` in it (`'#[test]'`). Every command
runs through `shell`, in the repository root, with `ASSAY_TREE` (the tree under test), `ASSAY_STATE` (the
state folder, `.git/assay`), `ASSAY_STEPS` (the steps of this bench) and, for a selector, `ASSAY_BASE`; during a mutation, `ASSAY_MUTATED_FILE` (the broken file: select the tests that can see it).

## Project
| Setting | Value |
|---|---|
| `shell` | Command prefix that runs a command line (`sh -c`). Required. |
| `ratio` | Quota: the reservoir of test seconds refills by one second every `ratio` real seconds. Above 0. |
| `quota` | Quota: `on` refuses a bench while the reservoir is empty; `off` never refuses (the reservoir is still paid and shown). No default. |
| `full` | Seconds the reservoir holds when full (`ratio 30, full 1`: one minute of green tests buys a 30-minute pause). |
| `neutral` | Path patterns that never change the code key (docs, lists): editing them is never a fix. |
| `work-list` | The project's task list; the bench ends with the next task. |
| `work-item` | The prefix of a task line (`-`). |
| `refusal-skips` | Task prefixes skipped when the quota refuses (tasks that need a bench). |
| `order-skips` | Task prefixes never given as the next order (decisions that wait for a human). |
| `on-exit` | Command run on every exit of the bench. Optional. |
| `detach` | How the background queue leaves: `native`, or a command prefix (`systemd-run ...`). |
| `background-copy` | Command run before the queue leaves (`ASSAY_TREE` set); its last line = a frozen copy of the tree, with `.git` reaching the real state. The queue plays THAT folder: editing the working folder no longer stops it. Optional. |
| `idle`, `idle-seconds` | Command run when the background queue has been empty that long (stop a VM). Optional. |
| `red-message-chars` | How many characters of a red message are kept (C10), so a flaky test keeps the whole cause its red named (default 2000, 0 refused). |
| `cause-words` | What opens the line of a cause in a command's output (C19): the first such line is said for a run without a verdict, else its last line. Default `REFUSED:` `UNKNOWN:`; a list replaces them. |
| `first-rank-budgets` | Queue: how many budgets a never-measured or changed test may take in the foreground. |
| `blind-note` | Task written to `work-list` when a mutation goes unseen; `{mutation}` and `{tests}` filled. |

## Findings (C28): what a test did beyond its verdict
| Setting | Value |
|---|---|
| `findings` | Every kind once, `kind=mode`: `state`, `contagion`, `mute`, `stale`; modes `off`, `warn`, `refuse`, `skip`, `repair` (`contagion` never repairs, `mute` only off/warn/refuse). Required. |
| `slow-factor`, `slow-run` | Contagion judged only: a test is slow above this percent of its typical time (median of its last greens); this many slow in a row make a contagion. |
| `repairs` | Pairs `key 'command'`: the command `assay between` runs when a test changed this probe key (`state=repair`). |
| `repairs-red` | Pairs `key 'command'`: the test that changed this key is RED by name AND the command puts it back, so the next tests never inherit the residue (`state=refuse` or `state=repair`; a key is in `repairs` or `repairs-red`, never both). Optional. Both repair commands see `ASSAY_KEY` and `ASSAY_BEFORE` (the value before the test): they put back that value. |
| `isolated` | Queue step only, `isolated 'reason'`: each test plays on its own throwaway copy of the system, several at once; a slow run is said as load, never a contagion (C28). Reason required. |
| `lanes` | Queue step only, `lanes N` (default 1): tests its runner plays at once, given to it as `ASSAY_LANES`; the foreground is planned and judged in wall time (C4, C13). |
| `foreground` | Queue step only, `foreground all`: every selected test runs in the foreground, nothing queued; allowed time = the planned wall time + `reserve` (C4). |
| `marks` | Level of the last-green mark (C1). `test` (default for a queue step): each test diffs from its own last green, a red keeps no mark, one red never replays every other test. `step`: one mark for the whole step (the only level of a batch or prepare step). |
| `marks-bases` | Queue step, `marks test` level (C1): at most N selector calls per pass (default 16, 0 refused). Past them the smaller groups of tests (by last green) replay whole: never a test skipped. Lower = cheaper selection, more replays. |
| `findings-allow` | Groups `kind test key 'reason'` (key `-` for a contagion): a typed exception; a test the step lacks = dead, refused. |
| `stale-check` | Stale judged only: command printing one line per artifact older than its sources (`<artifact> <why>`), nothing when fresh. |
| `stale-repair` | `stale=repair` only: command that rebuilds what `stale-check` named; checked again after. |
| `load-check` | Optional (C13): command printing one line per FOREIGN heavy job running now (nothing = none), read at each step's start and at an overrun. An overrun beside a named job is LOAD (not judged, bench UNKNOWN), never SLOW; a failing check excuses nothing. |

A queue's runner hands `assay between <step> -` the probe before its first test, then `assay between <step> <test>`
after each one (`assay-probe key=value` lines on stdin, every other line ignored; none at all = the state is not
measured, judged by the `state` mode, never repaired); exit 0 go on, 1 that test is red, 2 stop playing (the rest
stays queued). Print the probe from an exit trap, so a test that exits by itself still prints it.

## Automatic mutation (`assay run --mutate auto`)
| Setting | Value |
|---|---|
| `mutate-swaps` | Pairs `from to`, tried in order: a word matches whole words, a symbol matches between spaces. |
| `mutate-drops` | Prefix symbols removed from the operand they stand against (`!x` => `x`), tried after every swap; never after a name (`vec!`), never before `=` or `[`, never in a string. |
| `mutate-skip-lines` | A line starting with one of these (after indentation) is never mutated. |
| `mutate-skip-containing` | A line holding one of these anywhere is never mutated. |
| `mutate-chain-swaps`, `mutate-binding-words` | A swap among the chain operators is refused on a line starting with one of them or holding a binding word (`if let` chains). |
| `mutate-test-files` | Path patterns of test files, never mutated. |
| `mutate-test-marker` | The item after a line starting with this marker (up to its `;` or its closing brace; a marker quoted later in a line, as in a comment, counts for nothing) is test code, never mutated; code after that item is mutated; the marker before an out-of-line module (`mod name;`) makes that FILE test-only instead (C14). |
| `mutate-paths` | Path patterns that may be mutated (also the git pathspec of the diff). |
| `mutate-first` | Command printing the patterns of first-ranked files (cheapest to rebuild). Optional. |
| `mutate-history` | How many commits back a mutation may be looked for when nothing changed since the last green. |
| `mutate-from` | The commit mutations start from while no mutation proof exists (a project that adopts mutation, a new machine); without it, the whole code is mutated. |
| `mutate-history-paths` | Paths whose commits make that window (default: `mutate-paths`). |
| `mutate-copy` | Folder of the bench's own copy where mutants play (default: `mutants` beside the bench state, on the project's own disk: never the system's temporary folder, which under WSL is a Linux path Windows tools cannot run from). One per project, kept between runs so its build stays warm; only files that differ are rewritten. Never the working folder. A relative path is read from the project root: `../<name>-mutants` keeps `../sibling` path dependencies valid (a copy inside `.git` breaks them, so the default is refused by name when a manifest has one). |
| `mutate-env` | `NAME=value` words given to every command played in that copy (e.g. its own build folder, and `FORGE_PRIORITY=0`: mutants play in the background, so a build somebody waits for, a commit gate first, never queues behind them). The copy's own git index is always given (`GIT_INDEX_FILE`). |

## Declared defects (C41): every test seen red once on a real defect
| Setting | Value |
|---|---|
| `defects` | The file of the defects, one line each: `<test> @@ <file> @@ <text there exactly once> @@ <text put in its place>`; `#` opens a comment line. Optional; with it `defects-proof` is required. |
| `defects-proof` | `refuse`: a green pass plays the missing proofs, a test blind to its defect ends it red and holds `assay proven`; `warn`: played and said, the verdict unchanged; `off`: only `assay run --mutate defects` plays them. |
| `defects-when` | `pass` (default): after a green pass; `queue`: also as soon as the detached queue turns such a test green. A bench started meanwhile waits for the one defect that plays. |
| `defects-no-proof` | Words of a red message that prove nothing (e.g. `'cut: no end'`, what a launcher says of a test it cut). Optional. |

## Steps
| Setting | Value |
|---|---|
| `kind` | `batch` (one command, exit code = verdict), `queue` (one test at a time, foreground within the budget, the rest in the background, charged to the quota) or `prepare` (runs when its fingerprint changes). |
| `select` | `covers` (test headers), `crates` (Cargo graph), `always`, `command <line>` (changed paths on stdin, test names or `all-word` on stdout), or `rules <file>` (C34: the rules file of the project, read from the bench's tree; grammar in `crates/assay-select/src/rules.rs`, `all-word` required). |
| `tests` | Path patterns of the step's test files. |
| `manifests` | `select crates`: patterns of the Cargo manifests. |
| `covers-tag`, `ceiling-tag` | Header prefixes of a test file: the paths it covers, its ceiling in seconds. |
| `all-word` | The word meaning "everything", in a header or a selector's answer. |
| `all-if`, `no-effect` | Paths that select everything; paths that select nothing. |
| `run` | Command line; `{tests}` = the selection, each name formatted by `test-arg` (`{}` = the name). |
| `test-arg`, `all-args` | Format of one selected test; what `{tests}` becomes when everything is selected. |
| `budget` | Milliseconds; a slower run is an alarm: the bench goes on and ends red. |
| `exceptions` | Typed budgets `name ms`; a run elects one by printing `assay-budget <name>`. |
| `limit` | Milliseconds after which the command is stopped. |
| `ceiling` | Queue: the ceiling of a test without one in its header. |
| `reserve` | Queue: foreground time kept for the step's own preparation, out of its budget. |
| `budget-revised` | The proof of the last RAISE of `budget` (cause measured, gain tried and its number, C13): a budget higher than the one last accepted needs a new proof, or the settings are refused. Lowering needs none. |
| `regress-percent` | Queue: a green test slower than its own baseline (its longest last green) by more than this percent is replayed once, and ends the bench RED, named, if slow again (C13). Absent: the step budget alone judges. |
| `count-word` | The word after the number of tests run (`passed;`): zero counted is red. |
| `fingerprint` | Prepare: command printing what the target holds; a change runs the step. A run may print `assay-reset <step>` and `assay-note <text>` (said in the log, C27). |
| `before`, `after`, `after-budget` | Queue: command before playing; command reading the played output on stdin, and its budget. |
| `unknown-code` | Exit code meaning "target unreachable": unknown, never green, never red, for every step kind (prepare, batch, queue, background: one decision, `plan::exit_of`). |
| `only-with` | Steps that must run in the same bench for this one to run. |
| `on-request` | Queue, C39: `'<reason>'`: the step plays ONLY when `--steps` names it, all its selected tests in the foreground; never in the background queue, a full suite, nor `assay proven` without `--steps`. |
| `mutation` | `judge`: this batch step also judges a mutation; `red-word` in its output = seen. |
| `red-word` | The word of a red line, recalled before the verdict. |
| `remote` | C36: WHERE the command runs: a template holding `{run}` (the command line as one shell word), e.g. `ssh build@host cd /srv/x '&&' {run}`; absent = here. Read as it is: a template between quotes is refused (it would name one unknown program). The word is quoted for the project's `shell` (sh family or `cmd`; another shell is refused). The tree is sent by `before`; verdicts are written here. |
| `remote-for` | C36: `all` (default: every run uses `remote`) or `background` (queue step: the detached queue alone runs remotely, the foreground stays here). Refused without `remote`. |
| `remote-limit` | C36: milliseconds of ONE remote call (required with `remote`, never 0): a remote machine is prepared before it plays, so the step's `limit` would cut it. The detached queue sends all its tests in one call. |
| `remote-superseded` | C36 (queue step with `remote`): milliseconds under which a remote call of the detached queue ENDS when a newer tree's queue waits for it; it is asked to end first, so the template's program can give back the machine it took. An older call, or no setting: it goes to its end. |
| `remote-start` | C36 (queue step with `remote`, under `remote-limit`): milliseconds a call of the detached queue waits for a remote machine to START it, given to the template as `ASSAY_REMOTE_START_MS`. The template then prints `assay-remote: none <why>` and the queue plays here. Absent: it never comes back here. |
| `remote-check` | C36 (queue step with `remote`): command asked here before each call of the detached queue; another code than 0 = nothing is sent, the tests stay queued, its cause is said. E.g. a script that fetches the `SETTINGS.md` of the assay the remote machine builds and asks `assay known -`. Optional. |

A queue's runner prints `assay: <test> green|red|unknown <ms> [<preparation ms>]` per test played (`<ms>` = all it held its
lane; the preparation, a VM copy for example, is part of it and never a regression of the test), and `assay-red: <test> <message>`
for the first red line of a test (recalled before the verdict, kept with a flaky test).
