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
`git config core.hooksPath .githooks` once per clone: commits are refused unless the personal-data
scanner and `crates/assay-gates` are green and the message is English.

## License
MIT.
