# assay: the contract

assay was born from a 1,016-line shell test bench (2026-11-29 to 2026-12-03). This file is the CONTRACT:
each line is a capability of that original bench which assay MUST keep, carried by a test that would go
red if it disappeared. A capability dropped is written here with its reason.

## What is COMMON (here) and what stays with the PROJECT
- Common: everything that DECIDES (what to replay, in which order, when to refuse, what to charge, what
  to mutate).
- Project: how to RUN a test (a command declared in `assay.conf`), its words (header tags, mutation
  operators, neutral paths), and its own hardware (a VM, a coverage map): plugged in as commands, never
  copied here. Nothing project-specific is written in this repository (gate: `crates/assay-gates`).
- OS knowledge (detaching a process, the machine-wide lock, time): ONE crate, `assay-os`. Nowhere else.

## Capabilities (C1...)
C1  "Last green" mark PER STEP = git tree of the folder's state, uncommitted work included (throwaway
    index: the user's index is never touched), in `.git/assay/<step>`. Red = mark unchanged: everything
    changed since the last green is replayed next time.
    LEVEL `marks test` (queue step, the DEFAULT since 2026-12-16; `marks step` = the level above): each test also
    has ITS OWN last green (state `test-marks`, `<step> <test> <tree>`, one line per existing test), like a build
    system's per-target test cache. A test replays when the step's selection, run from ITS mark, names it, or when
    it has no mark (never green, or red: a red LOSES its mark and replays until green, a failure is never cached).
    A test the selection leaves out, and that waits in no queue, saw nothing it can see change: its mark moves to
    the tree. One red therefore replays itself and what changed, never every other test. A test with no own mark
    starts from the step's mark. One selector call per DISTINCT base, never per test, and at most `marks-bases` (default
    `MAX_BASES`, 16) per pass: past them the smaller groups are replayed whole (over-replay, never a skip), so the cost stays bounded
    at any number of tests; the pass line says `N of M tests, K selector call(s)`. Tests
    `each_test_replays_from_its_own_last_green`, `marks_file_bounded_and_per_step`, `marks_level_read_per_step`,
    `selection_cost_is_bounded_at_ten_thousand_tests`.
    AGAIN (2026-12-19): `assay run --again <step>:<test>[,...]` replays the named tests on THIS pass whatever
    changed (a proof whose conditions changed, e.g. a foreign build beside it, never its code), like Bazel's
    `--nocache_test_results` for one test: they join the selection AT RANK 0 (`plan::priority_with_again`: played in
    this pass's foreground, never queued; 2026-12-20 a forced test was queued behind four changed ones and its
    verdict missed the pass), nothing else replays for them, their verdict writes their marks like any other. A name without its step, a step the bench does not
    run, a test the step lacks, or `--again` with `--mutate` = a NAMED refusal before anything is forced. Tests
    `a_test_named_again_replays_on_unchanged_code_and_only_it`, `again_names_a_step_and_a_test_or_is_refused_by_name`,
    `again_reaches_its_own_step_only_and_never_rides_a_mutation`, `a_test_forced_again_is_ranked_first_never_queued`.
C2  Code key = the tree WITHOUT the paths declared neutral (bench lists, docs): editing a list or a doc is
    never a "fix" (neither for flaky detection nor for repair).
C3  PURE selection per step from the changed paths: by covered paths in test headers (path, directory,
    pattern `*.css`, the project's "all" word); by the Cargo crate graph (touched crate + its dependents; a
    package at the repository's root holds its `src`, `tests`, `examples`, `benches` and `build.rs`, test
    `the_package_at_the_root_holds_its_sources_and_nothing_else_of_the_root`);
    when in doubt, EVERYTHING; paths without effect (`*.md`) run nothing. A changed test file selects
    itself and the tests whose header names it by path (those that judge the other tests), never every test, even
    inside a path that selects everything (test `a_changed_test_also_plays_the_tests_that_judge_the_tests`). `assay select <step> [--tree <tree>] [--mutated <file>] [--each]` gives
    the step's choice for paths read on stdin, on one line (names, or the all word): a pre-commit asks the bench's
    own selector, never a copy of it (test `given_paths_are_read_line_by_line_and_a_choice_prints_on_one_line`); headers and manifests are read in the given tree, else in the folder's tree, measured first (test `a_selection_for_given_paths_reads_the_measured_tree`). The tree's test headers and crates are read once per step and tree, whatever the cases and the bases, and a failed read is never kept (test `a_tree_is_read_once_for_every_case_and_base`).
    The crate selection equals a brute-force oracle on 20,000 random workspaces (it never skips a test that
    can go red, never plays one that cannot), and this repository's own reference scenarios
    (`crates/assay-select/scenarios.txt`) replay against its real manifests: a widened line is red until
    rewritten with its reason.
C4  BOUNDED foreground: the step's budget; rank 0 (new, changed, never measured) up to
    `first-rank-budgets` budgets, rank 1 background reds, rank 2 this change, rank 3 the queue; equal rank:
    shortest first, then by name; the first always runs; everything else goes to the background queue, nothing is lost.
    A queue's test is a test file, or a crate (`select crates`: no header, ceiling = the step's).
    A runner that plays N tests at once (`lanes N`, given to it as `ASSAY_LANES`, the one source) is planned and
    judged in WALL time: each next test taken by the first free lane (`assay_queue::wall_ms`). `foreground all`:
    every candidate runs in the foreground, the queue stays empty, the pass gives every verdict (a background queue
    stops at any file change, C11). Test: `assay_queue::tests::lanes_plan_wall_time_and_all_leaves_no_queue`.
C5  Estimated duration = the LONGEST of the last 3 greens; never measured = the test's declared ceiling. A duration is
    the one of the machine the FOREGROUND plays on: a green of a queue played elsewhere (C36) never joins them; a test
    only ever green there is known (never rank 0) and costs its ceiling. 2026-12-23: GitHub's 1.7 s stood for 3.3 s here,
    a plan of 20 s took 34 s. Test: `a_time_measured_on_another_machine_never_joins_this_ones`.
C6  Stop at the first red in the foreground.
C7  Test-time quota: a reservoir refilled by one second every `ratio` seconds, capped at `full`; only
    green is charged, once; a mutation run charges everything it plays; settings in the project's file,
    missing or not a whole number => REFUSED (never a default). `quota on|off` (no default): `off` never
    refuses, the reservoir is still paid and shown. Test: `assay_quota::tests::quota_off_never_refuses_but_still_counts`.
C8  A quota refusal names the NEXT TASK (the first open line of the project's work list), never "wait".
C9  Repair: empty reservoir BUT background reds AND code key changed since the last red AND a commit since
    that red carrying a `Measured: <command> => <what it showed>` line AND none of these reds repaired
    before => the reds ALONE replay, ONCE; otherwise refused, the reason named. The order after a red
    says: measure, fix, replay once, and names the next task to do meanwhile. Every other test waits in
    the background queue in C4 rank order (a new test first), never in arrival order.
C10 Flaky: red then green under the SAME key = a hidden bug, recorded (test, key, date, red message kept whole up to
    `red-message-chars` characters, default 2,000, so the cause it named survives),
    cleared only by a command that writes the cause.
    THE QUEUE IS THE BENCH'S, shared by every queue step: a step that chose keeps the waiting tests of the others
    (`assay_queue::queue_after`), the background plays each test by the runner of ITS step, and a step that stops (no
    verdict, target unreachable) holds no other back (`assay_queue::next_owner`); a test name belongs to one queue step,
    twice is refused (`queue_owners`). 2026-12-22: a second queue step wrote its one test over 67 waiting ones. Tests:
    `a_queue_step_never_drops_the_waiting_tests_of_another`,
    `the_background_plays_every_step_and_a_stopped_one_holds_no_other_back`.
C11 Background queue: one test at a time, one background run (kernel lock), yields as soon as a bench
    takes over (at its first preparation ahead of the queue step, never only at the queue: a deployment
    must not wait behind background tests), resumes at the next bench; it OWNS the tree it started on:
    re-measured after each test, any other tree (unreadable included) stops it (with `background-copy` it plays a
    frozen copy of the bench's tree, so an edit of the working folder never stops it: `plan::copy_root`), its tests kept queued for
    the next bench, a running full suite ended mixed (C12); "queue empty" is never said while tests wait; timestamped,
    capped journal. A run that only waits to switch the hardware off (idle) holds a kernel lock and is
    ended by the next bench (never left holding the detached slot); it starts from the file NOW at assay's path, even
    when an install replaced the running one (`assay_os::own_exe`); a background that cannot start says so, and a
    runner that gives no verdict stops its step with the runner's last words in the journal's title (never a mute stop).
    A foreground bench writes `front` only while it holds `front.lock`; the queue removes a `front` whose lock is free
    only while IT holds `front.lock` (busy = a bench took the front since it was read: the queue yields). Model
    `spec/Front.tla` (TLC: no live bench ever loses its marker, the queue always ends); `FrontOldRemove.cfg` (removal
    without the lock) and `FrontMarkerFirst.cfg` (marker before the lock) MUST fail. Test
    `a_stale_front_is_removed_only_under_its_lock`.
    It yields only to a LIVE bench: the foreground holds a kernel lock while its `front` marker exists, a
    marker whose lock is free is a dead bench's leftover, removed and journaled, the queue goes on. Every
    stop (yield, runner not started, no verdict, tree moved) is a journal line with its reason, never silent.
    Its greens move their own marks (C1) to the tree it played, so no bench queues them again
    (`a_background_green_moves_its_own_mark_and_a_remote_one_brings_no_time`). HAND-OVER: a bench writes the queue it
    wants (`background-next`) BEFORE it asks whether one runs; the running queue reads that wish AFTER it released its
    lock and goes on with it. Tests chosen for a newer tree meanwhile (`queued-for`) stay queued for it, whatever the
    older tree's verdicts (`an_older_queue_leaves_the_newer_benchs_tests_waiting`,
    `a_queue_goes_on_with_the_tree_a_bench_wanted_while_it_ran`). Model `spec/Handover.tla`; `HandoverReadFirst.cfg` and
    `HandoverAskFirst.cfg` MUST fail.
    A detached run never keeps its caller's output: on Windows assay's own standard handles are made
    non-inheritable before it starts (`assay_os::keep_own_std_handles_from_children`), so `assay start` read by a
    shell or an agent ends when it has started the run. Test: `a_detached_run_never_keeps_the_output_pipe_of_its_caller`.
C12 Full suite: no manual command; queued in the background on exit when none is running, one per
    TREE (never a commit: the tests play the folder; the tree is re-measured after each test, any change =
    a MIXED suite that certifies nothing), pause `ratio` x its duration; report = background reds + last
    tree with a green full suite.
C13 Time budget per step (single source), overrun = ALARM: the bench goes on then ends RED with the order
    to shorten (split first: fewer tests in the foreground); a budget is RAISED only with a NEW Pareto proof,
    `budget-revised '<cause measured; gain tried and its number>'`: the state `budgets` keeps each step's last
    accepted budget, a higher one without a new proof refuses the settings before any test, lowering is free
    (`plan::budget_revision`, test `a_budget_goes_up_only_with_a_new_pareto_proof`). `regress-percent N` (queue):
    a green test slower than its own baseline (longest last green) by more than N % ends the bench RED, named,
    unless foreign load is beside it (`assay_queue::regressed`, test
    `a_test_slower_than_its_baseline_by_more_than_the_percent_is_named`). A test over its baseline is first replayed
    ONCE, alone with at most two others (`CONFIRM_MAX` 3; more slow at once = judged as measured): slow again or without
    a verdict = accused, red = RED, back to its usual time = a passing freeze of the machine, said, and the replay's time
    is the one remembered (`assay_queue::confirmed`, tests `a_slow_test_is_accused_only_when_its_replay_is_slow_too`,
    `a_step_replays_a_slow_test_once_and_accuses_it_only_if_slow_again`). It judges the test's OWN time: what its runner
    says it spent preparing its place (4th word of its verdict line) is taken off both sides, and stays in the plan (C5)
    and in the foreground's budget (`a_slower_preparation_never_makes_a_test_regressed_and_still_counts_in_the_plan`). A slow step does not set its mark; its last 5 lines are said as `SLOW <step> said: <line>` (`plan::slow_words`), bench lines like the SLOW line; beside foreign load they say `LOAD <step> said:`, and a green file step over its plan says `LOAD:` or `SLOW:` by the same verdict (`plan::Budget`, one label for every line of one overrun; tests `only_a_step_over_its_budget_says_its_words`, `a_green_step_over_its_plan_is_measured_again_a_red_one_never_timed`). A queue step is judged against what
    its own plan let through: the budget, or the planned estimates plus the reserve when rank 0 took more (C4).
    Choosing the tests of a queue step (`marks test`) is judged against the step's budget too, its time on the
    `selection` line: over = `<step> selection` SLOW (2026-12-23: 17 min of choice, said nowhere; test
    `choosing_the_tests_over_the_steps_budget_is_said_and_ends_red`).
    A step played by a mutation (C14) is never judged on its time: it rebuilds what the mutant broke; its overrun says
    `NOT JUDGED:` (test `a_step_at_its_budget_holds_and_one_over_is_slow`).
    Foreign load = every OTHER live assay bench of the machine (each bench, foreground, mutation or queue, holds
    the kernel lock of one of `assay_os::BENCH_SLOTS` slots under `<user state>/benches/` and names its project
    there; slots are never deleted, so space stays bounded), then what the project's `load-check` names; test
    `another_live_bench_of_the_machine_is_load_never_slow`, `a_bench_sees_every_other_live_bench_of_the_machine_and_never_itself`.
    The machine ITSELF is load when it is slow: an overrun times a fixed piece of work of assay's own (computing, a
    program started) against the middle of the last 15 benches' starts here (`<user state>/benches/pace`); twice that or
    more is named and the overrun is LOAD (`assay_os::MachineBench::slow_now`; fewer than 5 kept = nothing excused; test
    `a_machine_is_slow_only_at_twice_its_usual_pace`).
    A slow foreground NAMES the tests over their past estimate, biggest gap first (`assay_queue::over_estimate`,
    test `a_slow_foreground_names_the_tests_over_their_estimate_biggest_first`).
    An overrun BESIDE foreign load is not judged: when `load-check` names heavy work at the step's start or at the
    overrun, the line says LOAD with those names, the mark is not set, and the bench ends UNKNOWN (never RED) unless
    something else is red; a check that fails excuses nothing (`plan::load_beside`, tests
    `the_load_beside_an_overrun_is_every_name_seen_once_and_none_without_a_name`, `a_step_at_its_budget_holds_and_one_over_is_slow`).
    Test: `assay_queue::tests::the_foreground_is_allowed_what_its_own_plan_let_through`. A slow prepare step shows its
    own last words (directives left out), so the bench log names the part that grew. Time a command spent waiting
    at a memory door is not its own: every command gets a fresh `ADMIT_WAIT_REPORT` file (passed across WSL by
    `WSLENV`), and past its limit it goes on while the waits reported so far keep it within limit + waits (the
    frozen `wait|done <id> <ms>` lines of admit, re-read once a second); its measured time leaves the waits out, and
    that time alone is judged against the step's budget (no step reads a clock of its own). Tests:
    `a_wait_at_the_door_never_makes_a_step_slow`, `no_step_reads_a_clock_beside_the_runs_own`,
    `assay_os::tests::a_wait_the_door_reports_is_taken_off_the_limit`, `…a_wait_report_counts_closed_and_open_waits_and_the_limit_grows_by_them`.
    A step cut at its limit while the door had granted it half the cores it asked or fewer (`cores <granted> <asked>` in the
    wait report; one core fewer excuses nothing: a build that never gets them all must still be able to end red) is the machine's LOAD, unknown with the grant named, never red (tests
    `a_step_cut_short_of_cores_is_the_machines_load_never_a_red`,
    `a_run_cut_short_of_cores_says_the_grant_and_a_finished_one_never_does`).
C14 `--mutate <test>`: the test plays in the queue step that OWNS it, the other queue steps and their preparations are not
    asked; a batch step with `mutation judge` plays first, because it builds what the test plays on, but its red tests
    never give the verdict (test `a_named_mutation_builds_first_and_only_its_test_judges`); nobody owns it, or its step is not played = a NAMED refusal; so is a folder equal to the commit, where no defect was
    placed (test `a_test_is_never_called_blind_on_a_folder_where_nothing_is_broken`). Automatic: a mutant one step does not see goes
    to the next step that can judge it, blind only once every judge missed it (test
    `a_mutation_reaches_the_step_that_owns_or_sees_the_test`).
    Automatic mutation: (selector told `ASSAY_MUTATED_FILE`, the broken file, so it selects who can SEE that line,
    test `a_selector_is_told_the_mutated_file_only_during_a_mutation`; before any mutant, the UNMUTATED BASELINE:
    each file's judging tests play once on the original code (one green there is not played again for the next file,
    the code being the same: test `a_test_green_on_the_original_code_plays_once_whatever_the_files`), red or unbuilt there = the run is refused, its
    red tests named with their cause (test `a_red_baseline_names_its_tests_and_their_cause`), and
    no proof is written, test `a_mutant_is_judged_only_by_tests_green_without_it`; cut at its limit or its target
    unreachable there = UNKNOWN (code 3), never red, test `a_baseline_that_gave_no_verdict_is_unknown_never_red`; code
    any `#[cfg(...)]` that requires `test` gates is test code, test
    `code_that_only_a_test_build_holds_is_test_code_whatever_the_form`; the mutated file counts as a
    changed path for the baseline too, though nothing differs, or a selection by changed paths plays no test there,
    test `the_baseline_of_a_mutated_file_selects_by_that_file_though_nothing_differs`; after every swap, a
    `mutate-drops` prefix (`!`) is removed from the operand it stands against, never `!=`, a macro or a string,
    test `a_negation_against_its_operand_is_dropped_and_nothing_else_is`) ONE mutant per HUNK (a run of consecutive lines of one file, cut every
    `LINES_PER_MUTANT` = 40 lines of code: a new file of 500 lines is broken in every part, not once, test
    `a_long_hunk_is_broken_once_per_slice_and_every_blind_place_shows_in_one_run`) ADDED since the last mutation
    SEEN RED (the tree of a `red` proof; no such proof yet: since the commit `mutate-from` declares, what is older being said
    never mutated, else since the empty tree, test `a_first_mutation_starts_from_the_declared_commit_until_a_proof_exists`; never since the last green, never a
    `none` proof), outside comments and tests: the hunk's first line carrying a swappable operator from the project's
    list (chain swaps refused on binding lines; a symbol only where an operand ends before it, so `move || x` or
    `f(|| x)` opens a closure and is never swapped); a mutant that does not build (the step's build fails, or every red
    test's first red line is a compiler `error`) gives way to the hunk's next line, never counted seen. Mutants play
    ONE AT A TIME (a red must say which one it saw), first-ranked files first, a file's hunks together. A mutant seen
    red goes to state `mutation-killed` (the base, then `file from to text`) at once and is never replayed against
    that base; a ledger of another base is ignored. Every blind hunk is named in the same run. A hunk with no
    swappable line is `bare`: said, recorded, never judged. Code built only for ANOTHER system (a `#[cfg(...)]`
    naming the system false here, on its item, block or statement, or a `mod x;` so declared, and every file
    below it) is never mutated here: no test of this system contains it; a hunk of only such lines is
    `elsewhere`, said and recorded, judged by a bench on that system (test
    `code_built_for_another_system_is_set_aside_by_its_braces`). Tests = test files
    (`mutate-test-files`), lines of the ITEM a test marker gates, from the marker to that item's `;` or closing brace, never the rest of the file (the marker counts only where it starts the line: one quoted in a comment marks nothing), and files a parent module declares
    under the marker (`#[cfg(test)]` then `mod name;`: test-only, and every file below it). Each hunk so set aside is
    named in the run (`TAKEN FOR TEST CODE`), so a marker read too wide shows itself. Mutants play in the
    bench's OWN copy of the tree, never in the working folder (the way a CI checks out a commit): the copy
    (`mutate-copy`, read from the project root when relative, default `mutants` beside the bench state, on the project's own disk) is brought to exactly the tree,
    rewriting only the files that differ, before the first mutant; its commands see `mutate-env`; the copy is a
    linked worktree with its own git folder (`<copy>.git`: index, detached HEAD), so a command in it, or a repository a
    test creates, never writes the user's index, their branch or a shared one (test
    `a_command_in_the_copy_touches_only_the_copys_own_index_and_head`); a path dependency that leaves the repository
    refuses the default copy by name and asks for `mutate-copy` (test
    `a_dependency_outside_the_repository_refuses_the_default_copy`); a blind note goes to the working folder's work list; editing the working folder during
    a run changes nothing (tests `the_copy_becomes_exactly_the_tree_and_rewrites_only_what_differs`,
    `mutants_play_in_one_stable_copy_per_project_never_the_working_folder`). Original kept, put back on EVERY exit
    and at the next entry, in the folder the mutant was written in (state `mutation-where`); a mutation with no
    effect = refused; red REQUIRED; never a
    full suite on mutated code. Nothing added since then: the most recent change of the window
    (`mutate-history`) that offers one, first-ranked files over the whole window first; renames followed; the proof
    still names what the change itself left unjudged (`Plan::naming`, test
    `a_plan_of_the_history_window_still_names_what_the_change_left_unjudged`).
    Proof: every run on a tree that did not move writes state `mutation-proof` = the tree BEFORE the mutants, then
    one `blind <mutation>` per hunk no test saw and one `unbuilt <mutation>` per hunk no swap built (first, so line 2
    names them), one `red <mutation>` per hunk seen red (`none` when nothing at all could be broken), one
    `bare <file:line>` per bare hunk, one `elsewhere <file:line>` per hunk built elsewhere, and, when a hunk is
    unproven, `base <tree>` = the base the run started from: a partial proof never moves the base (its unproven
    hunks are replayed next run). A run whose tree moved writes nothing. A commit gate judges each committed file:
    content equal to the proof's tree AND named by no `blind`/`unbuilt` line (a gate reading lines 1-2 only refuses
    every partial proof: fail-closed). Tests `a_proof_names_its_tree_and_only_a_verdict_makes_one`,
    `only_a_mutation_seen_red_moves_the_mutation_base`, `a_partial_proof_lists_its_unproven_hunks_first_and_keeps_its_base`,
    `a_partial_proof_never_moves_the_mutation_base`.
C15 Exit codes: 0 green, 1 red, 3 unknown (hardware unreachable: never green), 4 quota refusal.
C16 Every RED test message repeated at the end of the bench; final line `ORDER:` to execute. A red STEP's `BENCH RED`
    line carries its cause (`plan::bench_red`, at most `RED_CAUSE_CHARS`): the last `panicked at` line, else the last
    line ending `FAILED`, else the last non-empty line (a runner goes on past its failing test): a reader that relays
    that line alone still has the cause. Test `a_red_step_names_its_cause_on_the_bench_red_line`.
    A command cut at its limit names, on its last line, the programs its tree still ran (the deepest three), read
    before the tree is stopped, in 5 s at most (`assay_os::tree`, test `a_cut_run_names_the_deepest_programs_of_its_own_tree`).
C17 The bench reads its whole configuration before acting (refusal before any test runs). A setting nothing reads (a project setting written after a `step` line, which belongs to that step; a misspelt name) is refused by name: it would change nothing while the file says it does.
C18 Detached launch of a long bench + `status` to read verdict, reds, ORDER, END.
C19 A queue with nothing to play runs no preparation (no deployment for nothing; a preparation serves the NEXT queue
    step); a queue step without a verdict lets the next queue steps play, the bench ends UNKNOWN and says the runner's
    last word (`a_step_without_its_target_never_stops_another_queue_step`); a preparation whose
    target is unreachable (`unknown-code`) = unknown, never green; the same code means unknown for every step kind,
    batch included (one decision, `plan::exit_of`; 2026-12-15 a batch step ignored it and ended the bench red).
    The cause of a run without a verdict (`cause::of`, the one rule: bench, queue, baseline) is the FIRST line that opens
    with a word of `cause-words` (default `REFUSED:` `UNKNOWN:`), else the last line that is no protocol line. `assay cause`
    answers it for the text on stdin: a `remote` template asks it for a machine's log. A detached queue that stops, is not
    sent, or finds a defect no test sees keeps its line in the state (`background-said`): the next pass and `assay
    status` say it (`BACKGROUND queue: ...` while tests wait, `BACKGROUND defects: ...` until they are played again); the next
    queue starts from nothing (2026-12-31: « the runner gave no verdict », the refusal read by hand on the remote machine).
    Tests `a_run_without_a_verdict_says_the_line_written_for_its_cause`,
    `a_queue_without_a_verdict_keeps_the_cause_its_machine_wrote`,
    `a_stop_of_the_queue_is_said_while_tests_wait_and_the_defects_until_they_play`.
C20 The bench a project used before assay keeps its rules: each one (foreground choice, queue memory,
    quota, full suite due, sabotaged line) is ported as-is into `crates/assay/src/old_bench.rs` and compared with
    assay on 20,000 drawn cases, every kind of answer drawn more than 1,000 times; a gap is declared in its header,
    never hidden. Test: `the_foreground_choice_equals_the_original_queue_on_twenty_thousand_cases` and its four siblings.
C21 `assay gates`: the SHARED gates, one verdict for every project, on every file of the repository it runs in
    (tracked and new, not ignored): English, no machine path, no real e-mail (RFC 2606 domains pass), no fleet IP
    (100.64/10), no phone number (E.164 `+` 8 to 15 digits, or national `0[1-9]` + 8 digits, a whole word; never a
    longer digit run nor `0123456789`), no IBAN (ISO 13616 shape AND mod-97 check), no account name (`USER`/`USERNAME`, last segment of `HOME`/`USERPROFILE`, generic accounts
    excluded), no word of the private list (`PERSONAL_DATA_GUARD_TERMS_FILE`, JSON `{"terms": [...]}` or one term per line with
    `#` comments; absent = generic mode, said), except the account
    the repository is published under (owner of its `origin` URL: public by construction).
    No secret either (gate `secret`): a token whose issuer gives it a fixed prefix, followed by a body long and random
    enough, or the header of a private key followed by its body; a pattern, a placeholder or a header quoted alone is no
    secret. The line is named, the value never (tests `every_known_token_is_red_at_its_length_and_not_below`,
    `a_pattern_a_placeholder_or_a_word_is_no_secret`, `a_private_key_is_red_with_its_body_and_its_header_alone_is_not`).
    A private term is never printed. Exceptions TYPED in `.assay-gates` (`<gate> <path> <type> <reason>`,
    types translation, fixture, covered, oracle, serialized); a dead exception is red. Exit 0 clean, 1 findings, 2 could
    not measure. `--only a,b` judges a subset, `--skip a,b` every gate but those (exceptions of the gates
    not judged neither used nor dead; skipping every gate is refused, 2). `--list` prints the gates, one per
    line: THE list other tools read (stack), never copied. Gate `heavy-door`: in a script or program (sh,
    ps1, rs, py, js...), a heavy program of `crates/assay-gates/heavy.txt` (a VM, a model server, a native
    build) started in COMMAND position outside every door of that list is red; a mention (a process list, a
    log name) and a comment are not launches. In a script (sh, ps1) a program kept in a variable is red on the line
    that starts the VARIABLE (`& $Bin`, `"$bin" -m`), when the same file gives it its value (what a
    command that READS the name answers, `$(count x.ps1)`, is no program; `$(command -v x)`, `$(which x)` still are); a program asked a `light`
    option of the list (`--version`) answers and leaves: no launch (tests
    `a_heavy_program_kept_in_a_variable_is_red_where_it_starts`, `a_heavy_program_asked_a_question_is_light`). A line continuing a command (`\` `` ` `` `^`) is never a comment. A door
    asked to refuse at once (`--no-wait`, a Rust `wait: false`, outside quotes) is red too: the door waits, and
    refuses by itself only what can never fit the machine. Gate `ps-exit-code`: in PowerShell (ps1, psm1), a
    variable assigned from `Start-Process ... -PassThru` without `-Wait` whose `.ExitCode` is read must have its
    `.Handle` read too (Windows PowerShell 5.1 leaves `ExitCode` empty otherwise: every success read as a failure);
    judged per variable up to its next assignment (`$p = Resolve-... $p` is another object), a backtick
    continuation is one launch. Gate `ps-param-shadow`: a script-scope assignment (`$x +=`, or `$x =` of anything
    but `$true`, `$false`, `[switch]...`, `[bool]...`) to one of the script's own `[switch]` parameters, names
    compared ignoring case (`$bail` IS `[switch]$Bail`: a string is refused at run time), is red; a `function` body is its own scope, never
    judged; comments and quoted strings are not code (a here-string or a `<# #>` block is still read: known).
    Gate `ps-drive-variable`: `$name:` followed by anything but a name character, in code or a double-quoted
    string, is red (a variable on a DRIVE: PowerShell refuses the whole file before its first line); `${name}:`,
    `$env:PATH`, `$script:x`, `[x]::y`, single quotes, a backtick escape and comments stay green. Gate
    `ps-function-dashdash`: a bare `--` (outside quotes) among the arguments of a Verb-Noun command, after an
    assignment or a call operator too, is red (PowerShell eats it as that command's end of parameters; `'--'` is
    passed); a program (`x.exe -- y`) and a call through a variable (`& $f`, not seen: known) are not judged. Both
    skip here-string bodies (known). Gate `yield-wake`: a Rust file that reads `asked_to_yield` and never names a
    ledger wake (`LedgerWake`, `wait_ledger_change`) is red: a job asked to give way is woken by the kernel, never
    seen only at a fixed turn (judged per file, comments never count; a file that wakes in one loop and polls in
    another passes: known). Gate `network-rest`: a code line that pings the machine itself with a count, only to let
    time pass, is red (2026-12-23: Windows lost its IPv4 loopback, a 3 s rest lasted 9 and accused the code under
    test): `sleep N`, or `waitfor /t N <unused name>`. Gate `group-kill`:
    the `kill` program given a negative number (a group) without `--` before it is red, in Rust and in shell: the one
    of Ubuntu 24.04 (procps 4.0.4) reads `kill -KILL -1398999` as `-1`, every process of the machine (2026-12-23: a
    server ended twice, as root); Rust calls kill(2) itself (`assay_os::signal`, admit's `end_group`). Gate `lock-discipline`: the shell scripts of the repository judged as a whole by C32
    against its `.assay-locks` (none = nothing declared, so any lock a script takes is red): every shared resource
    of every repository is declared at its commit; a malformed `.assay-locks` is red at line 0. Gate
    `concurrency-model` (C37): a code file that takes a point of `crates/assay-gates/concurrency.txt` is named by a
    model's `\* covers:` line, or excused by type (`serialized`: one point serializes every writer, named). A point
    counts outside a `"…"` literal and, when it starts with a letter, at the start of a word (a checker that looks for
    the word takes no lock); a lock sent as text is not seen (said); a test module in its own file is judged as inline. `fcntl(` is not a point: it also sets fd flags.
    Gate `file-size`: a code file (closed list of extensions, `size::CODE_EXTENSIONS`) holds at most
    `size::MAX_CODE_LINES` (800) lines; above, it is declared `file-size <path> ceiling <lines> <reason>` and judged
    against that ceiling, which only goes down: over it, under it (lower it), or back under the limit (remove it) =
    red. A ceiling is typed (`ceiling` for `file-size` only, a number above the limit). Why: assay's `main.rs` reached
    2,929 lines unbounded, one module per command never written.
    Gate `copied-code`: the blocks copied inside the repository (C23, 3 lines and 40 tokens at least) are ONE number,
    zero unless declared `copied-code . ceiling <copies> <reason>`; it only goes down (over, under or back to zero =
    red). A file kept as a copy on purpose is excused by type. Red names the blocks that touch the change. Not seen:
    the same rule in other words, or a shorter expression (a type built by one function closes that one).
    Tests: `crates/assay-gates` (`personal`, `scan`, `copied`, `heavy`, `powershell`, `yieldwake`, `netrest`, `groupkill`, `the_repository_passes_its_own_gates`,
    `a_script_lock_is_declared_in_every_repository_or_the_gate_is_red`,
    `a_big_code_file_is_red_unless_its_ceiling_holds_it_and_the_ceiling_only_goes_down`,
    `a_code_file_over_the_limit_is_red_and_a_ceiling_only_goes_down`).
C22 A running bench is never watched: `status` before its END answers UNKNOWN (3) with the next task without a
    bench (as C8), never its progress; after it, the verdict lines, a refusal's own words included (test
    `a_refused_run_says_why_in_its_status`); `assay next` prints that task alone, for any tool that must name it.
C23 `assay copies [--min-lines N] [--min-tokens N] [--ignore a,b*] [--list] [--jscpd-limits] <path>...`: copied blocks between
    files (Rust, shell, PowerShell), jscpd 4.3.0's verdict exactly: its own grammars and Prism engine, its
    Rabin-Karp detector, its finder order (named files first, folders breadth-first). First line = number of
    copies; `--list` adds `<language> <file> <first> <last> <file> <first> <last>`. Every file is read, the
    biggest included (a gate); `--jscpd-limits` skips what jscpd skips (over 100 KiB or 1000 lines), for a
    parity run only (`ignored_lines_and_oversized_files_are_not_read`). Exit 0 measured, 2 refused
    (missing path, unknown option). Tests: `crates/assay-copies` (`jscpd_quirks_are_kept`, values printed by
    jscpd itself), `copies_reads_files_in_jscpd_order`, `ignore_pattern_matches_one_component`.
C24 `assay agent <pre|post|post-failure|stop|start> [--harness claude|codex|gemini]`: hooks for ANY coding-agent
    harness, one payload on stdin, the harness's own answer on stdout (`crates/assay-agent/harnesses.txt`: a new
    harness = lines there), ALWAYS exit 0 (our bug never blocks a tool call). A payload led by a byte order mark is
    read (`assay_json::parse`, test `a_leading_byte_order_mark_is_skipped`); one that cannot be read is said on
    stderr, never a silent allow. `pre` FIRST refuses any command that
    starts a heavy program outside a memory door, in the command itself or in a script it names (read one level,
    unless the same simple command starts that script through a door, which then counts it whole
    (`a_script_started_through_a_door_is_counted_by_that_door`);
    `heavy::command_refusal`, the SAME list and matcher as the `heavy-door` gate; test
    `a_typed_command_or_a_script_it_runs_is_refused_outside_the_door`). `pre` REFUSES a command that renders
    a verdict (`verdicts.txt`, data) when the same signature already went green on the exact state of the folders
    it runs in (git-listed files, size and write time; a run whose output passed through a `cut` word after the
    test, `| head`, is never recorded green: test `a_verdict_shown_in_part_is_never_green`), unless a piece before the test may write files (judged
    through its `wrap` words and `NAME=value` assignments: `wsl -e sh -c 'cd x && t'` starts `cd`);
    `#replay:binary|machine|timing` lets it run, any other
    kind is refused. `post` records a green (`post-failure` never) only when the output says green: no `red` word, no `exit` word (`code`, `rc`...) followed by a number other than 0, and a staged run told to run again (`relancer`, `pending`) is no verdict. `stop` reads the transcript from where it
    left it (at most 64 MB a turn) and writes where the session lost its time, cause by cause (a replay =
    the same test signature with no edit and no piece that may write in between: the SAME rule as `pre`; a background
    wait = only the idle tail between the agent's last tool call and the notification; a failure = the time from its
    gesture to the next one, or to the agent's last line when a new prompt came first, never the human's pause:
    `a_failure_never_pays_for_the_pause_before_the_next_prompt`), with its lost share against
    a RATCHET (one file per user: the lowest share a session reached over at least 60 min of tool time, it only goes
    down; above it the report says LOST SHARE ABOVE ITS RATCHET; `the_lost_time_ratchet_only_goes_down`), then names ONCE, by job NAME (a rebuild under a new pid is the same job; a name gone at a stop is forgotten),
    the development work still held through the memory door (`admit jobs --below 2`; harness answer
    `block-stop`, never when `stop_hook_active`); the report also gives each context WINDOW of the session (between
    two compactions): its floor (first request's input), its peak, what hooks injected and how much of it a block
    already injected in the same window repeated (a block is known by its `[source: X]` line, else its first line:
    `the_parts_of_a_split_doc_are_not_repeats_the_same_source_is`), the tool output, and the harness's own pre/post compaction counts
    (`a_window_has_its_floor_peak_repeats_and_the_harness_count`, at most 6 closed windows kept, the newest one shown, `closed_windows_are_bounded`), and the hook
    REFUSALS of the week (Monday, UTC), every session added, against the week before (`week.tsv`, 8 weeks kept;
    `the_ledger_adds_deltas_keeps_eight_weeks_and_compares_with_last_week`); `start` gives the report
    back as context. State per user (`assay-os::user_state_dir`), bounded: 300 greens, 50 pending, 30 reports, 8 weeks.
    Tests: `crates/assay-agent` (`refuses_the_same_key...`, `every_harness_answer...`, `counts_a_replay...`, `a_shell_write_before_a_test...`),
    `crates/assay-json`.
C27 A GREEN prepare step's output is dropped, except its `assay-note <text>` lines, said in the bench log after
    `<step> done`: a step that splits its own time (a VM start: door, boot) is read in the verdict.
    Tests: `crates/assay/src/plan/tests.rs` (`notes`).

C28 FINDINGS: what a test did BEYOND its verdict, one rule set for every project (`crates/assay-findings`, pure).
    Three questions, four kinds: inputs up to date (`stale`: the project's `stale-check` names what is older than
    its sources, judged before any step); effects declared (`state`: a probe the runner reads after each test and
    hands to `assay between <step> <test|->` on stdin as `assay-probe key=value` lines, `-` = the baseline before
    the first test; NO probe line = the state is NOT MEASURED, never « every key gone »: the kept state stays the
    last measured one, refused under `refuse`/`repair`, never repaired; a key a repair PUT BACK is kept at its
    value before the test, never the leftover (else the next test is accused of putting it back); `contagion`:
    `slow-run` tests in a row each above `slow-factor` % of their typical time = the MEDIAN of their last greens,
    the culprit = the test right before them, `-` = the preparation, PROVEN by replaying the first slowed test
    ALONE, once); failure explained (`mute`: a red test that printed no cause). Every kind declared with its mode
    (`findings kind=mode`, never a default): `off`, `warn` (said, recalled before the verdict), `refuse` (red;
    a contagion only when PROVEN), `skip` (UNKNOWN, back in the queue, never green: the tests after a changed
    state are not played, the slowed tests are not recorded, stale inputs end the bench), `repair` (state: the
    key's `repairs` command runs IN `between`, never in the runner; stale: `stale-repair` then a second check;
    a failed repair is a refusal; a key under `repairs-red` is BOTH: the test is red by name and the key is put back,
    so the tests after it run on the delivered state; every repair command sees `ASSAY_KEY` and `ASSAY_BEFORE`; the last line a repair that worked printed is shown
    with the finding, `repaired, it said: …`, the only witness of why the state was left changed). A mode that means nothing for its kind is refused (a mute red is never
    repaired or skipped). Typed exceptions `findings-allow kind test key 'reason'` (key `-` for a contagion): an
    allowed state change is still repaired, never a finding; an exception naming a test no queue step has is
    dead, refused (`an_exception_lives_as_long_as_any_queue_step_has_its_test`). Before the first test (`between <step> -`) the probe is read TWICE, nothing between (two `assay-probe`
    lines): one read, or a key whose value differs, is refused by name (a program's chatter, never the state).
    `between` exits 0 go on, 1 the test is red (`assay-red:` line), 2 stop playing. A queue step declared
    `isolated 'reason'` plays each test on its OWN throwaway copy of the system, several at once: nothing crosses
    from one test to the next, so a slow run there is LOAD (said `load:`, never refused, skipped nor replayed; the
    step budget, C13, judges the time), never a contagion; `isolated` without a reason, or on another kind, is
    refused (`an_isolated_queue_step_says_load_never_contagion`). Tests:
    `crates/assay-findings` (`a_probe_key_that_changes_with_no_test_between_two_reads_is_noise_never_state`,
    `a_changed_state_follows_its_mode`, `a_contagion_names_the_test_before_it`,
    `every_kind_is_declared_once_with_a_mode_that_means_something`, `a_residue_reds_its_test_by_name_and_is_put_back_for_the_next`).

C29 `assay init`: the `assay.conf` of a Rust repository comes from ONE template (`crates/assay/template.conf`,
    compiled into the binary), never from a sibling's copy. What differs is READ from the project: the crates of
    its Cargo workspace (`members`, plus `.` when the root is also a package), under the folder `forge.conf`
    names (`workdir`). It writes `BACKLOG.md` (the work list) when absent, reads the result back whole (C17), and
    NEVER overwrites an existing `assay.conf` (refused by name). assay's own `assay.conf` IS the rendered template.
    Tests: `members_are_read_on_one_line_or_several_with_the_root_package`,
    `the_rendered_conf_reads_whole_with_the_fleet_settings`, `assay_benches_itself_with_the_template`,
    `init_writes_the_template_once_and_never_overwrites`.

C30 THE RESULT STORE: every verdict (foreground and background queue, one write door `write_results`) joins
    state `results`, one line per test `<step> <test> <tree> <green|red|unknown> <ms>`, keyed by the tree it judged
    (like Bazel's action cache or a CI results database). A reader ASKS `assay result <step> <test> --tree <tree>`:
    the verdict on that tree, or « not played on <tree> » (exit 3). The tree is required and a result of another
    tree never answers, so a stale verdict cannot be read by construction; never grep a log for a verdict.
    Bounded: one line per test. Test: `a_result_is_asked_by_test_and_tree_and_another_tree_never_answers`.
    SHARED STATE (C4, C10, C30): the foreground bench, its queue and `flaky-fixed` all read, change and write the
    memory (`durations`, `queued`, `queued-red`, `red-keys`, `flaky`), the result store, `test-marks`, `budgets`
    and the once-only `repaired` mark (C9). Each
    read-change-write holds `state.lock` from its read to its write (`with_memory`, `write_results`,
    `write_test_marks`), never across a command, never two at once in one process; a write goes through a temporary
    of the writing process only (`<name>.writing-<pid>`), one a killed writer left is swept after an hour. Model
    `spec/Memory.tla` (TLC: a red the queue recorded is never written away); `MemoryNoLock.cfg` MUST fail. Tests:
    `the_memory_is_rewritten_only_under_the_state_lock`,
    `a_write_uses_this_processs_own_temporary_and_only_stale_ones_are_swept`. Not under `state.lock`: the probe of
    `assay between` (C28), read before a test's repairs and written after them; a foreground test may run while the
    queue's last test ends (C11), so a project whose tests share the state a probe reads MUST serialise its
    `between` calls itself (a Linux desktop project: the lock its routes hold, test, probe and `between` included).

C31 STOP: `assay stop` ends the detached bench (`assay start`) with every program it started (Unix: each program
    under it, held first, and the group each leads, since every `assay` under it starts its commands in their own group,
    `assay_os::tree::Held`, the same for a step cut at its limit; Windows: `taskkill /T`), puts a running mutant's original back (`assay_mutate::restore`), and writes
    `STOPPED by assay stop: no verdict` in the bench log (`assay status` shows it). The body holds the kernel lock
    `body.lock` for its whole life and writes its run's pid `body.pid` under it: a pid is ended only while that lock
    is held, never a number left by a dead body. The proof of the stop is the BODY'S END (its lock released, waited
    8 s at most), never the kill's exit code (a child already gone makes `taskkill /T` fail on a dead run). Nothing
    running = said, exit 0, and a mutant a dead run left is put back. Never a manual kill. The body waits for its run
    WITHOUT collecting it (`assay_os::wait_keeping_number`: the number stays the run's), removes `body.pid` under
    `stop.lock`, and only then collects it; `assay stop` reads and ends the pid under `stop.lock`, released before it
    waits for the body's end. Model `spec/Stop.tla` (TLC: stop never ends a stranger that reused the number);
    `StopOldOrder.cfg` (collect, then remove) and `StopNoLock.cfg` MUST fail. Test
    `an_ended_run_keeps_its_number_until_it_is_collected`.
    `assay wait [<seconds>]` (540 when not said) blocks until that lock is released, never a poll, then says what
    `assay status` says and exits with the run's own code; still running at the limit, or ended without an END = 3
    (unknown). Test `a_wait_ends_with_the_run_and_says_its_own_verdict`.
    A run ASKED and not begun is neither ended nor dead: `assay start` writes `body.asked` before it starts the body;
    the body takes its lock, empties the log, then removes that mark. `assay wait`, `status` and `stop` read the mark
    first: a free lock beside it means "not begun", the log's END is the previous run's. A body that never takes its
    lock (20 s, declared) is said "never began". Test `a_run_asked_and_not_begun_is_waited_for_never_called_dead`.
    Two starts of the same run (same tree, same arguments) are ONE run: while it goes or waits for its turn, the second
    `assay start` joins it, starts nothing, and exits 0. Other code, other arguments, an ended or a dead run: a new run.
    A new run keeps the log of the one before (`bench-before.log`, one run), and `assay status` says its verdict until
    the new one has its own. Model `spec/Start.tla` (every order of two starts and their bodies; four counter-examples
    MUST fail). Tests `two_starts_of_the_same_run_are_one_run`,
    `a_start_beside_the_same_run_starts_nothing`, `a_new_run_keeps_the_verdict_of_the_one_before`.
    Tests: `stop_ends_only_a_run_written_under_a_held_lock`, `ending_a_tree_ends_the_programs_its_root_started`,
    `a_stop_is_proven_by_the_bodys_end_never_by_the_kills_code`.
C32 LOCK DISCIPLINE: `assay locks [<script>...]` judges the shell scripts of a project (default: every `*.sh` of the
    repository, tracked or new) against `.assay-locks` at its root, the way a thread safety analysis judges code
    against its GUARDED_BY declarations. `resource <name> <lock path as written>...` names the lock file(s) of a
    shared resource; `act <name> shared|exclusive <pattern>` says a line matching the pattern (literal characters,
    `.`, `*`, `+`, `^`, `$`, `|`, `\` escapes) touches it in that mode; a region whose caller holds the lock says so
    on its header line (`name() {` or a `case` arm `name)`) with `# needs-lock: <name> shared|exclusive`. Findings:
    R1 a lock on a path no resource declares, R2 an act without its lock or in a weaker mode, R3 a call of a
    needs-lock region (`<script> <name>` anywhere, `<name>` in its own file) without the lock, R4 two resources taken
    in opposite orders (deadlock), R5 a lock wait without end (`flock` without `-n`, `-u` or `-w`). « Look then act »
    (`flock -n FILE true`, the lock let go at once) holds nothing. A release on a line that also leaves (`exit`,
    `return`, `continue`, `break`) applies to that path only. Line based and path insensitive: a caller through a
    variable is not seen (said, never guessed). Exit 0 clean, 1 findings, 2 cannot judge (no or malformed
    `.assay-locks`, a declaration that names an unknown resource, an unreadable script). The analysis is a pure
    function (`assay_locks::judge`), proven against a step-by-step simulation of the shell on 20,000 drawn scripts.
    Tests: `the_analysis_agrees_with_a_simulation_on_drawn_scripts`, `an_act_under_its_lock_passes_and_a_look_then_act_is_red`,
    `a_shared_lock_never_covers_an_exclusive_act`, `a_release_that_leaves_never_changes_the_path_that_goes_on`,
    `every_wait_ends_and_every_lock_is_declared`, `a_needs_lock_region_is_held_inside_and_judged_at_each_call`,
    `two_locks_in_opposite_orders_are_a_deadlock`, `declarations_refuse_what_they_cannot_mean`.
C33 MAKE ROOM: when a build asks the bench for room, `assay make-room <words>` decides what to stop; the project's
    script reads the facts from its service manager and does the acts. Words: `up` (the shared resource runs), `live`
    (a foreground bench is live), `started` (that live bench already started the resource), `queue` (the background
    queue runs), `bench` (the ask is the bench's own build), `short` (memory is short); any other word is refused by
    name. Output, in order: `stop-queue`, `stop-resource`. A resource that is down frees nothing; a live bench keeps
    a resource it started (only its queue yields, when memory is short and the ask is its own); the queue yields
    only when memory is short; otherwise the idle resource is stopped, by the script under the resource's own lock
    taken without waiting. A pure function (`assay_queue::make_room`), equal to the original shell policy on all 64
    cases. Tests: `make_room_equals_the_original_idle_stop_policy_on_every_case`,
    `a_live_bench_keeps_the_resource_it_started_and_only_its_queue_yields`.

C34 RULES: a step's `select rules <file>` decides its selection from the project's rules file, read from the
    bench's tree (never a selector script of the project). Each changed path meets the FIRST `path` rule whose
    pattern matches (`{unit}` = one segment that must be a unit read by `units`), else `default` (none = all).
    Actions: skip, all, unit, covers (test headers), covers-as, test (itself), smoke (plus every all-word test),
    coverage (the project's coverage command, about the TREE: asked once per tree whatever the number of bases, told
    no base, test `coverage_is_asked_once_per_tree_whatever_the_bases`; failed or the all-word = everything), callers sh|slint (declarations
    around the changed lines, from git's `-U0` hunks; no base or a line outside every declaration = everything).
    `tests-only <line>` (one per marker, a whole line such as `#[cfg(test)]`): a Rust file every `mod x;` of which stands
    under such a line, and all it declares, never reaches the shipped program: `skip` whatever its path, and named to the
    coverage command (`ASSAY_TESTS_ONLY`, one path per line) which sets its lines aside; sources not read = every file
    ships (`assay_mutate::test_only_tree`, tests `a_file_every_declaration_of_which_is_gated_never_ships`,
    `a_file_that_never_ships_starts_nothing_where_the_rules_say_so`,
    `a_file_that_never_ships_is_set_aside_and_named_to_the_projects_map`).
    During a mutation, `owner-format` names the Cargo package owning the mutated file (exact root, longest module
    folder, then the module tree), unless the rules `skip` the mutated path (a package outside the workspace:
    cargo refuses `-p` on it). An empty selection with a `fresh-when` step in the pass runs `fresh-check`;
    failed = `fresh-select`. A line not understood = REFUSED; a tree or a text that cannot be read = everything.
    Outside a pass (`assay select`, no base) neither the coverage command nor the freshness check runs (they read
    state a pass owns): everything, like a selector given no tree. `assay select <step> --each` answers one line per
    input line (paths split by tabs), the tree and the rules read once; `--mutated <file>` gives a mutant's selection.
    Pure (`assay_select::rules`, I/O through `Facts`; texts read in one batch). Tests also
    `a_rules_step_selects_each_case_and_a_mutant_by_its_owner`, `a_selection_names_one_step_or_is_refused`. Tests: `a_rust_step_selects_the_touched_units_or_everything`,
    `a_vm_step_selects_by_headers_coverage_callers_and_smoke`, `a_rules_file_refuses_what_it_does_not_understand`,
    `a_rust_file_is_owned_by_the_package_whose_module_tree_holds_it`, `a_diff_gives_the_changed_ranges_of_the_new_side`.

C35 LANES: a launcher playing tests on N copies at once asks `assay lane` its decisions, never keeps a copy:
    `count` (lanes asked, at least 1, never more than the tests), `frozen` (failed or over its ceiling, not unknown,
    long enough: read the copy's journal and replay once), `verdict` (the judge's code first: 1 = red, 2 = skip the
    rest, other = red named; unknown wins; codes 1 and 124 name themselves, 255 = connection lost, any other = named;
    then too long, then green), `slowest <tag>` (longest gap between timed lines), `hollow` (output on stdin: a
    green over an error its SHELL wrote, a step that never ran, is HOLLOW: red, named, never kept; `assay each` applies
    it by itself to every project, without a setting; a killed job's notice is no error). Pure (`assay_queue::lane`).
    Tests: `a_play_is_green_only_when_everything_says_so`, `only_a_long_failed_play_is_suspected_frozen`,
    `the_slowest_step_is_the_longest_gap_between_timed_lines`, `the_lane_command_answers_each_question_or_refuses_by_name`,
    `a_shell_error_makes_a_green_hollow_and_a_job_notice_does_not`, `each_turns_a_hollow_green_red`.
C36 REMOTE: a step says WHERE its command runs. `remote <template>` (read as it is, never in quotes: refused; absent = here) replaces `{run}` by the
    command line (prepare, batch and queue alike) as ONE shell word, so `ssh <host> cd <dir> '&&' {run}` hands the
    remote shell the exact line; its stdout comes back and the verdicts are written HERE by the same code as a local
    run (results, marks, durations, queue). The line is quoted for the local shell only (ssh joins its words, the
    remote shell reads them once), in the words of the project's own `shell` (`remote::quotes_of`): `'...'` for sh, bash,
    dash, zsh, ksh; for `cmd`, a `"..."` whose every special character is held by `^`. Another shell with a `remote` =
    REFUSED. Sending the tree is the step's `before`, which runs here; the remote machine plays
    the tree it was sent, never a folder of its own. A template without `{run}` = REFUSED before any test. The
    environment assay gives a step (`ASSAY_LANES`, `ASSAY_TREE`) stays here: a template that needs it names it.
    A remote machine that cannot run the step (no KVM for a step that boots a machine) exits with the step's
    `unknown-code`: unknown, never green, never red (`plan::exit_of`, one decision for every kind).
    `remote-for background` (queue step only; `all` = default): the detached queue alone leaves, the foreground stays
    here in its budget (a remote machine may need minutes to get ready). Refused: another value, without `remote`.
    `remote-limit N` (milliseconds, REQUIRED with `remote`, refused without it or at 0) bounds ONE remote call; the
    step's `limit` keeps bounding what runs here (`remote::call_limit`). The detached queue sends its WHOLE queue in
    one remote call (`remote::queue_call`): each call prepares a machine (minutes); here it still plays one test per
    call. Tests the runner printed no verdict for go back to the queue, unknown. While it waits for the remote machine
    the queue is no load here (its machine slot released, C13), says so in the state `background-away` (a `make-room`
    script never stops it), and a bench that took over never costs it the verdicts that came back
    (`a_live_bench_costs_a_local_verdict_never_a_remote_one`).
    `remote-superseded N` (milliseconds; queue step with `remote`, never 0; absent = every call goes to its end): a call of
    the detached queue younger than N ends once a newer bench chose the waiting tests AND asked for its queue
    (`background-next`): its verdicts judge a tree nobody waits for while the newer tree's queue stands still
    (2026-12-28: 17 minutes). Older than N it is near its end and its greens are kept. The call's tree is ASKED to end
    (Unix: SIGTERM to its group, 20 s, then SIGKILL) so its template can give back the remote machine; Windows ends it at
    once and the remote run goes to its own end. The journal says `SUPERSEDED`, no verdict is written, the tests stay
    queued for the newer tree and the hand-over (C11) plays it. Tests
    `a_remote_call_is_ended_only_by_a_newer_tree_that_waits_and_while_it_is_young`,
    `a_stale_remote_call_ends_for_the_newer_tree_only_when_the_project_says_so`,
    `a_run_no_longer_wanted_is_asked_to_end_and_says_so`; model `spec/Handover.tla` (`CallOff`).
    `remote-start N` (milliseconds; queue step with `remote`, under `remote-limit`; absent = never): how long a call of the
    detached queue waits for a machine to START it. assay hands it to the template (`ASSAY_REMOTE_START_MS`), the only one
    that can ask; a template left without a machine gives its call back and prints `assay-remote: none <why>`: the queue
    then plays HERE for the rest of that run, by the rules of a local queue (one test per call, the step's `limit`, its
    times kept, a load again), and the journal says so (2026-12-31: an outage of the remote runners held 105 tests for 94
    minutes). Another failure stays unknown. Tests
    `a_queue_comes_back_here_only_when_the_project_allows_it_and_the_template_says_none`,
    `a_queue_no_remote_machine_took_plays_here_only_when_the_project_says_so`.
    `remote-check <command>` (queue step with `remote`; absent = none): asked HERE before each call of the detached queue;
    another code than 0 = nothing leaves, the tests stay queued and its cause is said (C19). Its first use:
    `assay known <SETTINGS.md|->` answers 1 and names each setting of this `assay.conf` that the assay of that document
    does not read (0 none, 2 no such document): a remote machine that builds the published assay refuses the whole file
    (C17) after minutes of preparation (2026-12-31, two runs lost). It compares NAMES: a new value of an old setting is not
    seen. Tests `a_queue_the_check_refuses_is_not_sent_and_its_cause_is_said`,
    `a_setting_the_other_assay_does_not_read_is_named_before_anything_leaves`,
    `a_project_newer_than_the_other_assay_is_told_by_its_exit_code`.
    Pure (`remote::remote_line`, `remote::remote_refusal`, `remote::remote_split`, `remote::remote_for_of`, `remote::remote_limit_of`,
    `remote::call_limit`, `remote::queue_call`). Tests:
    `a_remote_queue_plays_every_queued_test_in_one_call_bounded_by_its_own_limit`,
    `a_background_only_remote_never_takes_a_foreground_run_and_is_refused_where_it_means_nothing`,
    `a_remote_step_hands_its_exact_line_as_one_word_and_a_template_without_run_is_refused`,
    `a_line_sent_through_a_shell_template_prints_what_it_prints_here` (the real `sh`, and the real `cmd` on Windows),
    `a_line_for_cmd_is_held_whole`, `a_remote_step_needs_a_shell_whose_quoting_is_known`.
C37 MODELS: a protocol shared between processes (a lock, a state rewritten by several, a detached child) is proven
    by a TLA+ model checked by TLC, and assay checks it: `assay model <dir>/<Name>.tla...`. The model's own comment
    lines declare `\* counter-examples: A B` (each `<dir>/A.cfg`, against `<dir>/A.tla` when that module exists,
    else against the model: one rule of today removed), `\* anchored-by: <file> <test>` (the file must name the test
    as a whole word: the test that pins the model to the code), `\* covers: <path>...` (the code it speaks for, a
    folder ends with `/`), optionally `\* seconds: N` (the limit of one TLC run, default 600) and
    `\* also-green: A B` (more configurations that must pass, run after today's, against `A.tla` when it exists).
    A counter-example written `A=Inv` must be red on `Inv` itself: red on another rule = BROKEN (the model drifted);
    TLC names a violated invariant, a temporal property only when the `.cfg` declares exactly one (never guessed
    from the trace). A configuration named twice is refused. None of the first
    three = refused, never run (green and proving nothing). Today's configuration must END with TLC's « No error has
    been found »; each counter-example must fail BY A VIOLATION (an invariant or property violated, a deadlock):
    passing = BLIND, failing otherwise (syntax, a missing constant, the limit) = BROKEN, both red. A `.cfg` or a
    `.tla` of the folder that no model names is red (a check nobody runs); a header-less module that is a model's
    counter-example answers « checked with <model> ». The jar is `TLA2TOOLS`, else `tla2tools.jar` in assay's user state folder, else the
    pinned release fetched there once (`curl`, kept only when `git hash-object` names it `JAR_BLOB`); Java is `$JAVA_HOME/bin/java`, else
    the PATH's. Exit 0 every check good, 1 red or refused, 3 unknown (no jar and none fetched, Java too old: never green, never red),
    2 usage. `assay each` passes the unknown on: a part ending with 3 says `unknown`, the next part still plays.
    The bench step `models` of the template (`tests spec/*.tla`, `select covers`, `covers-tag '\* covers:'`,
    `all-if spec/`) replays a model when it, a file of `spec/` or the code it covers changes. The shared gate
    `concurrency-model` (C21) refuses a lock taken in code no model covers, a cover naming no file, and an
    anchor whose file no longer names its test.
    Pure (`assay_model::{plan, header, verdict, anchor_refusals, checks, orphans, missing_configs, java_of, jar_of, exit_code}`,
    `plan::each_unknown`, `assay_gates::concurrency::findings`). Tests:
    `an_anchor_whose_file_no_longer_names_its_test_is_red_at_commit` (assay-gates),
    `a_model_header_names_its_counter_examples_anchors_and_covers_or_is_refused_by_name`,
    `a_tlc_run_is_green_only_when_tlc_says_so_and_a_counter_example_only_by_a_violation`,
    `an_anchor_holds_only_when_its_file_names_the_test_as_a_whole_word`,
    `every_check_of_a_folder_belongs_to_a_model_and_has_its_configuration`,
    `a_models_plan_is_decided_from_its_folder_runs_refusals_and_counter_examples_alike`,
    `also_green_configurations_pass_and_a_counter_example_must_be_red_on_the_rule_it_names`,
    `the_exit_says_red_before_unknown_and_unknown_before_green`,
    `java_comes_from_java_home_when_it_holds_one_else_from_the_path`,
    `the_jar_is_the_variables_else_the_one_in_assays_state_folder`,
    `the_checker_is_fetched_once_and_only_with_its_pinned_content`,
    `an_unknown_part_is_said_unknown_never_red_and_the_rest_still_plays`,
    `a_lock_taken_in_code_no_model_covers_is_red_and_a_dead_cover_too`.
C38 PROVEN TREE: `assay proven` judges HEAD's tree and plays nothing: exit 0 when every test of every queue step has a
    green that still holds, 1 with `NOT PROVEN <step>: <tests>` (never green, red since, waiting, or able to see a
    change made after its own last green), 2 when it cannot judge (no commit, no queue step). Same marks, same selector
    as a run (C1): what it names is what the next run plays. The folder's uncommitted work is not judged. A publication
    asks it (forge F26). Test: `a_committed_tree_is_proven_only_when_no_test_waits_for_a_verdict`.
C39 ON REQUEST: a queue step with `on-request '<reason>'` is a trial too long or too heavy for every bench (a virtual PC
    installed from a key). It plays ONLY when `--steps` names it; its tests are selected, marked (C1), recorded (C30) and
    budgeted (C13) like any other, all in the foreground of that pass. Never queued in the background, never part of a full
    suite, no `remote`; without a verdict it stays unproven. `assay proven` leaves it out unless `--steps` names it, so a
    release asks for it and a daily publication is not held. Why: a project that cannot declare such a trial writes a script
    that decides by itself what to replay (2026-12-27: 31 minutes for one changed file). Test:
    `a_step_on_request_plays_only_when_named_and_is_never_queued`.
C40 OBSERVED READS: `assay reads <folder> <list> -- <program> [args...]` runs the program and writes to `<list>` the files of
    the folder that it, or any program it started, opened: relative names, sorted, each once. The exit code is the
    program's (128 + the signal that ended it). A runner compares the list with what the test DECLARES to read (`select
    covers`): a file opened and not declared would leave an old green standing when it changes (2026-12-27: 46 of 224
    checks of a project, one of them red a day unseen). The kernel tells it (Linux `fanotify` on a mount of the folder made for
    this program alone, root needed), the program runs untouched; two programs observed at once never see each other's
    files. Where nobody can tell (another system, no right, events dropped) the program still runs and the list is
    ONE line `UNOBSERVED <why>`: unknown, never « nothing read ». Not seen, said: a file only listed or tested for
    existence, a program handed to a service manager, one left running after the end. Tests:
    `a_program_is_seen_opening_its_files_by_any_name_and_its_code_is_kept`,
    `the_kernels_events_are_read_whole_and_a_dropped_one_is_said`, `a_file_is_named_from_the_folder_and_nothing_outside_is`,
    `a_list_nobody_could_make_is_never_an_empty_list`, `the_program_is_what_follows_the_separator_or_the_form_is_refused`.
C41 DECLARED DEFECTS: a test nobody ever saw fail protects nothing. The project's `defects <file>` holds one line per
    defect, `<test> @@ <file> @@ <text there exactly once> @@ <text put in its place>` (`#` opens a comment line; any
    other line, or one naming no test, is refused by name). A pass with nothing red, slow or unknown plays, before its
    verdict, each test never seen red on its line: the defect is placed in the bench's own copy (C14, never the working
    folder), the test plays in its own step (`--mutate <test>`), the text is put back, and once all are played the build
    and the preparations run again on the healthy code, so no later test meets a broken target; each build starts from the
    tree of the defect before it, never from its green mark (a broken programme would stay on the target). The proof (state
    `defects-seen`) is the object of the test's own file plus the line: rewriting either asks for a new one, nothing
    else does (a step by crates has no test file: its manifest stands for it). It is written at once, under
    `state.lock`: a run cut short resumes. Only the test's OWN red proves it: green = blind; a defect that does not
    build, or whose text is no longer there once, is a line to rewrite; no verdict, or a red message holding a word of
    `defects-no-proof` (a launcher's « cut »: a frozen machine says as much), is unknown, asked again. A test not green on
    the healthy code waits for its green, one whose step this pass does not play waits for that step: said, never
    counted against the pass. `defects-proof`: `refuse` = a blind test ends the pass RED, an unknown one UNKNOWN, and `assay
    proven` without `--steps` names every missing proof; `warn` = played and said, verdict unchanged; `off` = nothing by
    itself. `assay run --mutate defects` asks for them by name, a missing proof always counts. `assay defects` names the
    tests of the committed tree without a proof (0 none, 1 some, 2 cannot judge); `--placed` asks only whether each
    defect still has its place, in the folder as it is. Why: three tests had shipped that nobody ever saw fail, found
    because a person asked (2026-12-31). Tests:
    `a_green_pass_plays_each_test_on_its_defect_until_it_was_seen_red_once`, `a_blind_test_ends_the_pass_as_the_setting_says`,
    `a_defect_in_a_built_programme_leaves_the_target_before_the_next_test_and_at_the_end`,
    `a_cut_a_lost_place_and_an_unknown_test_are_no_proof`, `only_the_tests_own_red_proves_it`,
    `the_defects_are_asked_only_after_an_ordinary_pass_with_nothing_against_it`,
    `the_setting_decides_what_a_missing_proof_costs`, `a_defect_is_placed_only_where_its_text_stands_once`,
    `a_line_that_is_no_defect_is_refused_by_its_number`, `the_two_settings_go_together_and_know_three_words`.
    `defects-when queue` (default `pass`): a test that waited for its green gets it from the detached queue, minutes after
    the pass; its defect then plays at once, by the run `--mutate defects` the queue starts, never at the next pass only. A
    queue that turned none of them green starts nothing. That run holds `bench.lock` as any bench: a bench started
    meanwhile is never refused, it asks for its turn (`bench-waits`) and gets it after the one defect that plays, its
    target healthy again; the rest is its own to play (`spec/Turn.tla`, three counter-examples). Tests
    `a_test_the_queue_turned_green_plays_its_defect_at_once_when_the_project_says_so`,
    `a_blind_test_found_after_the_queue_is_said_by_the_next_pass`, `the_defects_leave_their_turn_to_a_bench_that_waits`,
    `a_bench_waits_for_a_defect_of_the_queue_and_is_refused_beside_another_bench`, `the_moment_of_the_defects_knows_two_words`.

## Publishing
English only, zero personal data, zero external crate, no machine path: `crates/assay-gates` (run by
`cargo test`: this repository passes its own `assay gates`, C21) and `.githooks/` (`git config core.hooksPath
.githooks`) refuse otherwise.
The public repository receives `stack publish` only (https://github.com/zenonlab/forge): the current tree as ONE commit on top of the
public main, under the publishing identity, tree and message scanned first; the working history stays
on the machine. The gates judging the tree are the installed `assay`; this tree already passed its own gates at commit (pre-commit, C21).
