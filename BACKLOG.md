# Backlog

One line per open item: `- [ ] <binary sentence>`; a closed item becomes `- [x]`.

- [x] assay has a work list: `assay.conf` named `BACKLOG.md` and the file did not exist (2026-12-11).
- [x] A project's `assay.conf` is written by `assay init` from one template, never copied from a sibling (C29, 2026-12-11).
- [ ] A compiler warning fails the bench of every Rust repository: on 2026-12-11 an unused import (`green_output`, agent.rs) passed the build, the tests, the mutation proof and the commit gates, and was seen only by chance in the Linux build. Close: a `deny warnings` setting carried by the template (C29) and by `stack check`.
- [ ] A first mutation run (no proof yet, empty base) walks a file one surviving line per run: forge took four runs for stack's `install`. Close: the first run plays every candidate line of a whole-file hunk and names every blind one in one pass.
- [ ] A file has a size ceiling that only goes down (code lines and items per file, typed exceptions: generated, table, oracle), carried by `assay gates` for the whole fleet: `crates/assay/src/main.rs` holds 1 826 lines (2026-12-11).
- [ ] A hunk none of whose mutants compiles (ctxroute-rs 2026-12-11, `ctxroute-gates/src/main.rs`, a `match` on `Ok(true)`/`Ok(false)`) leaves the campaign at "0 of 194 hunks blind", END 1, and no proof written, with no line saying why. Close: the final line names every hunk never judged ("NO PROOF: <file>:<lines> built under no mutant: move the decision into a tested function") and C14 says it.
- [ ] A mutation proof is written on a tree the pre-commit gates refuse (ctxroute-rs 2026-12-11: `machine-path` in a test seen only at commit, so the campaign was paid twice more). Close: `assay start --mutate` runs `assay gates` on the tree first and refuses to mutate a tree the commit will refuse.

- [x] (2026-12-11, done: keyed by name) `assay agent stop` heavy-job reminder keyed jobs by PID (`forgotten`), so a mutation campaign that rebuilds the same project (`forge <project>`, a new pid per mutant) is announced at EVERY turn end, 8 turns in a row measured: the reminder becomes noise the agent learns to ignore. Done = a job identity that survives a rebuild of the same work (name + its launching campaign, or name while seen at consecutive stops), the forgotten old build still said, C24 updated, test seen red on two pids of one name across two stops.
- C14 gap (2026-12-12): a hunk whose logic is only `!x` or a method call (`is_some_and`, `then_some`) is `bare`: never broken, and a commit gate passes it. A swap `!x` => `x` (and `is_some_and` => `is_none_or`) turns such a hunk into a mutant seen red or blind.
- C14 gap (2026-12-12): when the base offers no hunk and the history window is used, the base's own `bare` hunks are dropped from the proof (mutation_plan returns the window plan alone): the proof lists every bare hunk of the committed files.
- [x] heavy-door also turns red on a door request that refuses at once (`--no-wait`, `wait: false`) in any repository, typed exception with its reason only (2026-12-13: the bench VM refused while a build held the room; today guarded per project only: arch-config guard 98, llama-local test-ia-commun)
