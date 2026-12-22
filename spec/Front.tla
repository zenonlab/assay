-------------------------------- MODULE Front --------------------------------
\* counter-examples: FrontOldRemove FrontMarkerFirst
\* anchored-by: crates/assay/src/main.rs the_front_is_held_only_while_a_live_bench_holds_its_kernel_lock
\* anchored-by: crates/assay/src/main.rs a_stale_front_is_removed_only_under_its_lock
\* covers: crates/assay/src/main.rs crates/assay/src/steps.rs crates/assay/src/passes.rs crates/assay/src/detached.rs crates/assay-os/src/lib.rs
(***************************************************************************)
(* The background queue yields to a LIVE foreground bench (CONTRACT C11),  *)
(* checked over every interleaving of two benches and one queue.           *)
(*                                                                         *)
(* A bench takes the kernel lock `front.lock` (blocking), THEN writes the  *)
(* `front` marker (its pid), works, removes the marker, releases the lock. *)
(* A bench may die at any step after taking the lock: the kernel releases  *)
(* the lock, the marker stays behind (a stale front).                      *)
(*                                                                         *)
(* Before each test the queue reads the marker, then asks the kernel       *)
(* whether its lock is held (two separate reads): held = it yields; free = *)
(* the marker is a dead bench's, removed, and the queue plays on.          *)
(*                                                                         *)
(* The race (found by this model, 2026-12-21): between the queue's two    *)
(* reads a new bench takes the lock and writes ITS marker; the queue then  *)
(* removes a LIVE bench's marker and never yields to it. Today's rule: the *)
(* queue removes a stale marker only while it holds `front.lock` itself    *)
(* (non-blocking try): a bench writes its marker only under that lock.     *)
(*                                                                         *)
(* Checked: LiveMarked (a working bench's marker is never removed) and     *)
(* Termination. Negative checks, each MUST fail: FrontOldRemove.cfg (the   *)
(* removal without the lock), FrontMarkerFirst.cfg (marker written before  *)
(* the lock is taken).                                                     *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS Benches,      \* foreground benches (model values)
          Tests,        \* tests in the queue
          LockedRemove, \* TRUE = today's rule: a stale marker removed only under front.lock
          LockFirst     \* TRUE = today's rule: the lock is taken before the marker is written

None == "none"
Queue == "queue"

VARIABLES lock,    \* holder of front.lock: a bench, Queue or None
          marker,  \* the bench whose pid the marker holds, or None
          fpc,     \* a bench's step
          qpc,     \* the queue's step
          seen,    \* the marker the queue read
          left     \* tests the queue has still to play

vars == <<lock, marker, fpc, qpc, seen, left>>

Init == /\ lock = None /\ marker = None
        /\ fpc = [b \in Benches |-> "start"]
        /\ qpc = "read" /\ seen = None /\ left = Tests

(* --- a foreground bench ------------------------------------------------ *)
TakeLock(b) == /\ fpc[b] = "start" /\ LockFirst /\ lock = None
               /\ lock' = b /\ fpc' = [fpc EXCEPT ![b] = "locked"]
               /\ UNCHANGED <<marker, qpc, seen, left>>
WriteMarker(b) == /\ fpc[b] = "locked"
                  /\ marker' = b /\ fpc' = [fpc EXCEPT ![b] = "working"]
                  /\ UNCHANGED <<lock, qpc, seen, left>>
(* the faulty order: marker first, lock after *)
MarkerFirst(b) == /\ fpc[b] = "start" /\ ~LockFirst
                  /\ marker' = b /\ fpc' = [fpc EXCEPT ![b] = "marked"]
                  /\ UNCHANGED <<lock, qpc, seen, left>>
LockAfter(b) == /\ fpc[b] = "marked" /\ lock = None
                /\ lock' = b /\ fpc' = [fpc EXCEPT ![b] = "working"]
                /\ UNCHANGED <<marker, qpc, seen, left>>
Finish(b) == /\ fpc[b] = "working"
             /\ marker' = IF marker = b THEN None ELSE marker
             /\ lock' = None /\ fpc' = [fpc EXCEPT ![b] = "done"]
             /\ UNCHANGED <<qpc, seen, left>>
(* death: the kernel frees the lock, the marker stays *)
Die(b) == /\ fpc[b] \in {"locked", "working"}
          /\ lock' = None /\ fpc' = [fpc EXCEPT ![b] = "dead"]
          /\ UNCHANGED <<marker, qpc, seen, left>>

(* --- the background queue ---------------------------------------------- *)
ReadMarker == /\ qpc = "read" /\ left # {}
              /\ seen' = marker
              /\ qpc' = IF marker = None THEN "play" ELSE "ask"
              /\ UNCHANGED <<lock, marker, fpc, left>>
AskKernel == /\ qpc = "ask"
             /\ qpc' = IF lock \in Benches THEN "yielded" ELSE "stale"
             /\ UNCHANGED <<lock, marker, fpc, seen, left>>
(* the old rule: remove whatever marker is there *)
RemoveOld == /\ qpc = "stale" /\ ~LockedRemove
             /\ marker' = None /\ qpc' = "play"
             /\ UNCHANGED <<lock, fpc, seen, left>>
(* today: try front.lock; taken = remove and release in the same step; held = yield *)
RemoveLocked == /\ qpc = "stale" /\ LockedRemove
                /\ IF lock = None
                   THEN /\ marker' = None /\ qpc' = "play"
                   ELSE /\ marker' = marker /\ qpc' = "yielded"
                /\ UNCHANGED <<lock, fpc, seen, left>>
Play == /\ qpc = "play"
        /\ \E t \in left : left' = left \ {t}
        /\ qpc' = IF left' = {} THEN "finished" ELSE "read"
        /\ UNCHANGED <<lock, marker, fpc, seen>>

Done == /\ qpc \in {"yielded", "finished"}
        /\ \A b \in Benches : fpc[b] \in {"done", "dead"}
        /\ UNCHANGED vars

Next == \/ \E b \in Benches : TakeLock(b) \/ WriteMarker(b) \/ MarkerFirst(b)
                             \/ LockAfter(b) \/ Finish(b) \/ Die(b)
        \/ ReadMarker \/ AskKernel \/ RemoveOld \/ RemoveLocked \/ Play \/ Done

Fair == /\ \A b \in Benches : WF_vars(TakeLock(b) \/ WriteMarker(b) \/ MarkerFirst(b) \/ LockAfter(b) \/ Finish(b))
        /\ WF_vars(ReadMarker \/ AskKernel \/ RemoveOld \/ RemoveLocked \/ Play)

Spec == Init /\ [][Next]_vars /\ Fair

(* A bench at work always has its own marker: the queue can see it and yield. *)
LiveMarked == \A b \in Benches : fpc[b] = "working" => marker = b

(* Every run ends: the queue never waits forever on a dead bench's marker. *)
Termination == <>(qpc \in {"yielded", "finished"} /\ \A b \in Benches : fpc[b] \in {"done", "dead"})
=============================================================================
