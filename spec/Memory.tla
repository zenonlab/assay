-------------------------------- MODULE Memory --------------------------------
\* counter-examples: MemoryNoLock
\* anchored-by: crates/assay/src/main.rs the_memory_is_rewritten_only_under_the_state_lock
\* covers: crates/assay/src/main.rs crates/assay/src/selection.rs crates/assay/src/steps.rs crates/assay/src/detached.rs crates/assay-state/src/lib.rs
(***************************************************************************)
(* The bench's memory (`durations`, `queued`, `queued-red`, `red-keys`,    *)
(* `flaky`) and its result store are READ, CHANGED and WRITTEN back by     *)
(* several processes: the foreground bench (it moves tests to the queue    *)
(* and records its verdicts), the background queue (it records each test   *)
(* it plays) and `assay flaky-fixed`. CONTRACT C4, C10, C30.                *)
(*                                                                         *)
(* The race (found by this model, 2026-12-21): the foreground reads the    *)
(* memory, the queue records a test RED and writes, the foreground writes  *)
(* back what it read: the red is gone, never replayed, never said.        *)
(* Today's rule: every read-change-write of a shared state file holds      *)
(* `state.lock` from its read to its write (`with_memory`, `write_results`,*)
(* `write_test_marks`), never across a command, never two at once.         *)
(*                                                                         *)
(* Checked: RedKept (a red once recorded stays recorded: nobody here plays *)
(* it green) and Termination. Negative check MemoryNoLock.cfg MUST fail.   *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS UseLock  \* TRUE = today: each read-change-write holds state.lock

Procs == {"fg", "bg", "cli"}
None == "none"

VARIABLES red,      \* the stored queued-red: TRUE when it holds test t
          queued,   \* the stored queue: TRUE when it holds test t
          recorded, \* TRUE once the queue has WRITTEN t red
          local,    \* per process: the [red, queued] it read
          pc,       \* per process: "read", "write", "done"
          lock      \* holder of state.lock, or None

vars == <<red, queued, recorded, local, pc, lock>>

Init == /\ red = FALSE /\ queued = TRUE /\ recorded = FALSE
        /\ local = [p \in Procs |-> [red |-> FALSE, queued |-> FALSE]]
        /\ pc = [p \in Procs |-> "read"] /\ lock = None

(* What each process changes in what it read. *)
Change(p, m) ==
  CASE p = "bg"  -> [red |-> TRUE, queued |-> FALSE]   \* t played red: queued-red gains it, the queue loses it
    [] p = "fg"  -> [red |-> m.red, queued |-> TRUE]   \* the bench moves t back to the queue
    [] p = "cli" -> m                                  \* flaky-fixed rewrites the memory as it read it

Read(p) == /\ pc[p] = "read"
           /\ IF UseLock THEN lock = None /\ lock' = p ELSE lock' = lock
           /\ local' = [local EXCEPT ![p] = [red |-> red, queued |-> queued]]
           /\ pc' = [pc EXCEPT ![p] = "write"]
           /\ UNCHANGED <<red, queued, recorded>>

Write(p) == /\ pc[p] = "write"
            /\ LET m == Change(p, local[p]) IN red' = m.red /\ queued' = m.queued
            /\ recorded' = (recorded \/ p = "bg")
            /\ lock' = IF lock = p THEN None ELSE lock
            /\ pc' = [pc EXCEPT ![p] = "done"]
            /\ UNCHANGED local

Done == /\ \A p \in Procs : pc[p] = "done" /\ UNCHANGED vars

Next == (\E p \in Procs : Read(p) \/ Write(p)) \/ Done

Spec == Init /\ [][Next]_vars /\ \A p \in Procs : WF_vars(Read(p) \/ Write(p))

(* A red the queue recorded is never written away by another process. *)
RedKept == recorded => red

Termination == <>(\A p \in Procs : pc[p] = "done")
=============================================================================
