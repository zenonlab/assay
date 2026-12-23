-------------------------------- MODULE Stop ---------------------------------
\* counter-examples: StopOldOrder StopNoLock
\* anchored-by: crates/assay/src/plan/tests.rs stop_ends_only_a_run_written_under_a_held_lock
\* covers: crates/assay/src/main.rs crates/assay/src/commands.rs crates/assay/src/detached.rs crates/assay/src/plan.rs crates/assay-os/src/lib.rs
(***************************************************************************)
(* `assay stop` ends only the detached bench's OWN run (CONTRACT C31),     *)
(* checked over every interleaving of the body, its run and one stop.      *)
(*                                                                         *)
(* The body holds `body.lock` its whole life, starts the run and writes    *)
(* its pid to `body.pid`. A run that ended keeps its pid only until its    *)
(* parent collects it (a zombie on Unix, an open handle on Windows); after *)
(* that the system may give the same number to ANY new program.           *)
(*                                                                         *)
(* The race (found by this model, 2026-12-21): `stop` sees the lock held   *)
(* and reads the pid; the run ends, the body collects it, removes the pid *)
(* and exits; a new program gets the number; `stop` ends THAT program.    *)
(* Today's rule: `stop` reads the pid and ends it under `stop.lock`; the   *)
(* body takes `stop.lock` to remove the pid BEFORE it collects the run.    *)
(* So the number `stop` reads is the run's own until it is ended.          *)
(*                                                                         *)
(* Checked: NoStranger (a program that is not the run is never ended) and  *)
(* Termination. Negative checks, each MUST fail: StopOldOrder.cfg (the     *)
(* body collects first), StopNoLock.cfg (stop reads and ends unlocked).    *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS NewOrder, \* TRUE = today: the body removes the pid under stop.lock, then collects the run
          UseLock   \* TRUE = today: stop reads the pid and ends it under stop.lock

None == "none"

VARIABLES run,      \* "running", "ended" (number still reserved), "collected" (number free)
          stranger, \* "absent" or "alive": a new program that got the run's number
          ended,    \* TRUE when a stranger was ended
          pidfile,  \* TRUE while body.pid names the run
          bodylock, \* TRUE while the body holds body.lock
          stoplock, \* "free", "body" or "stop"
          bpc, spc, read

vars == <<run, stranger, ended, pidfile, bodylock, stoplock, bpc, spc, read>>

Init == /\ run = "running" /\ stranger = "absent" /\ ended = FALSE
        /\ pidfile = TRUE /\ bodylock = TRUE /\ stoplock = "free"
        /\ bpc = "wait" /\ spc = "start" /\ read = FALSE

RunEnds == /\ run = "running" /\ run' = "ended"
           /\ UNCHANGED <<stranger, ended, pidfile, bodylock, stoplock, bpc, spc, read>>
(* once the number is free, any program may get it *)
StrangerStarts == /\ run = "collected" /\ stranger = "absent" /\ stranger' = "alive"
                  /\ UNCHANGED <<run, ended, pidfile, bodylock, stoplock, bpc, spc, read>>

(* --- the body ---------------------------------------------------------- *)
BodySees == /\ bpc = "wait" /\ run = "ended"
            /\ bpc' = IF NewOrder THEN "lock" ELSE "collect-first"
            /\ UNCHANGED <<run, stranger, ended, pidfile, bodylock, stoplock, spc, read>>
BodyLock == /\ bpc = "lock" /\ stoplock = "free" /\ stoplock' = "body" /\ bpc' = "remove"
            /\ UNCHANGED <<run, stranger, ended, pidfile, bodylock, spc, read>>
BodyRemove == /\ bpc = "remove" /\ pidfile' = FALSE /\ stoplock' = "free" /\ bpc' = "collect"
              /\ UNCHANGED <<run, stranger, ended, bodylock, spc, read>>
BodyCollect == /\ bpc = "collect" /\ run' = "collected" /\ bpc' = "release"
               /\ UNCHANGED <<stranger, ended, pidfile, bodylock, stoplock, spc, read>>
(* the old order: collect, then remove the pid *)
OldCollect == /\ bpc = "collect-first" /\ run' = "collected" /\ bpc' = "old-remove"
              /\ UNCHANGED <<stranger, ended, pidfile, bodylock, stoplock, spc, read>>
OldRemove == /\ bpc = "old-remove" /\ pidfile' = FALSE /\ bpc' = "release"
             /\ UNCHANGED <<run, stranger, ended, bodylock, stoplock, spc, read>>
BodyRelease == /\ bpc = "release" /\ bodylock' = FALSE /\ bpc' = "done"
               /\ UNCHANGED <<run, stranger, ended, pidfile, stoplock, spc, read>>

(* --- assay stop -------------------------------------------------------- *)
StopLock == /\ spc = "start"
            /\ IF UseLock THEN stoplock = "free" /\ stoplock' = "stop" ELSE stoplock' = stoplock
            /\ spc' = "check"
            /\ UNCHANGED <<run, stranger, ended, pidfile, bodylock, bpc, read>>
StopCheck == /\ spc = "check"
             /\ spc' = IF bodylock THEN "read" ELSE "unlock"
             /\ UNCHANGED <<run, stranger, ended, pidfile, bodylock, stoplock, bpc, read>>
StopRead == /\ spc = "read" /\ read' = pidfile /\ spc' = "kill"
            /\ UNCHANGED <<run, stranger, ended, pidfile, bodylock, stoplock, bpc>>
StopKill == /\ spc = "kill"
            /\ IF ~read THEN UNCHANGED <<run, stranger, ended>>
               ELSE IF run = "running" THEN run' = "ended" /\ UNCHANGED <<stranger, ended>>
               ELSE IF run = "ended" THEN UNCHANGED <<run, stranger, ended>>
               ELSE IF stranger = "alive" THEN ended' = TRUE /\ stranger' = "absent" /\ UNCHANGED run
               ELSE UNCHANGED <<run, stranger, ended>>
            /\ spc' = "unlock"
            /\ UNCHANGED <<pidfile, bodylock, stoplock, bpc, read>>
StopUnlock == /\ spc = "unlock"
              /\ stoplock' = IF stoplock = "stop" THEN "free" ELSE stoplock
              /\ spc' = "done"
              /\ UNCHANGED <<run, stranger, ended, pidfile, bodylock, bpc, read>>

Done == /\ bpc = "done" /\ spc = "done" /\ UNCHANGED vars

Next == \/ RunEnds \/ StrangerStarts
        \/ BodySees \/ BodyLock \/ BodyRemove \/ BodyCollect \/ OldCollect \/ OldRemove \/ BodyRelease
        \/ StopLock \/ StopCheck \/ StopRead \/ StopKill \/ StopUnlock \/ Done

Fair == /\ WF_vars(BodySees \/ BodyLock \/ BodyRemove \/ BodyCollect \/ OldCollect \/ OldRemove \/ BodyRelease)
        /\ WF_vars(StopLock \/ StopCheck \/ StopRead \/ StopKill \/ StopUnlock)
        /\ WF_vars(RunEnds)

Spec == Init /\ [][Next]_vars /\ Fair

(* A program that is not the bench's run is never ended by `assay stop`. *)
NoStranger == ~ended

(* The body and the stop both end. *)
Termination == <>(bpc = "done" /\ spc = "done")
=============================================================================
