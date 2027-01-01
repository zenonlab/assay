------------------------------- MODULE Start --------------------------------
\* counter-examples: StartNoJoin=OneRun StartNoLock=OneRun StartEmptyLog=VerdictKept StartMarkFirst=OneRun
\* anchored-by: crates/assay/src/joined.rs two_starts_of_the_same_run_are_one_run
\* covers: crates/assay/src/joined.rs crates/assay/src/detached.rs crates/assay/src/commands.rs
(***************************************************************************)
(* Two `assay start` of the SAME run (same tree, same arguments) are one   *)
(* run, and no run erases the verdict of the one before (CONTRACT C31),    *)
(* checked over every interleaving of two starts and the bodies they ask.  *)
(*                                                                         *)
(* A start looks at the key of the last run asked, at the mark "asked" and *)
(* at `body.lock`; it joins that run or writes key and mark and starts a   *)
(* body. The body takes `body.lock`, keeps the old log, empties it,        *)
(* removes the mark, plays, writes its verdict, releases the lock.         *)
(*                                                                         *)
(* Paid 2027-01-01: a commit started its run behind the same one started   *)
(* by hand; it waited for the lock, emptied the log and replayed all. The  *)
(* model of `assay stop` existed, no model held two starts.                *)
(*                                                                         *)
(* Checked: OneRun, VerdictKept, Termination. Negative checks, each MUST   *)
(* fail: StartNoJoin (the old start), StartNoLock (look and write without  *)
(* `state.lock`), StartEmptyLog (the log emptied, nothing kept),           *)
(* StartMarkFirst (the body removes the mark before it holds its lock).    *)
(* Not in this model: a body that dies (the kernel frees its lock), and a  *)
(* different run asked between the two (the second same start plays again).*)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS Join,      \* TRUE = today: a start joins the same run that goes
          UseLock,   \* TRUE = today: look and write are one step under state.lock
          KeepLog,   \* TRUE = today: a log with a verdict is kept before it is emptied
          LockFirst  \* TRUE = today: the body holds body.lock before it removes the mark

Starts == {1, 2}
Nobody == 0

VARIABLES key,     \* TRUE once the run is noted
          asked,   \* the mark `body.asked`
          lock,    \* who holds `body.lock`
          log,     \* "empty" or "verdict"
          lost,    \* TRUE when a verdict was emptied away and kept nowhere
          spc,     \* each start: "look", "write" (only without state.lock), "done"
          bpc      \* the body of each start: "none", "want", "mark", "play", "end", "done"

vars == <<key, asked, lock, log, lost, spc, bpc>>

Init == /\ key = FALSE /\ asked = FALSE /\ lock = Nobody
        /\ log = "empty" /\ lost = FALSE
        /\ spc = [s \in Starts |-> "look"] /\ bpc = [s \in Starts |-> "none"]

Going == key /\ (asked \/ lock # Nobody)

(* --- assay start ------------------------------------------------------- *)
Ask(s) == /\ key' = TRUE /\ asked' = TRUE
          /\ bpc' = [bpc EXCEPT ![s] = "want"] /\ spc' = [spc EXCEPT ![s] = "done"]
          /\ UNCHANGED <<lock, log, lost>>
Look(s) == /\ spc[s] = "look"
           /\ IF Join /\ Going
              THEN spc' = [spc EXCEPT ![s] = "done"] /\ UNCHANGED <<key, asked, lock, log, lost, bpc>>
              ELSE IF UseLock THEN Ask(s)
              ELSE spc' = [spc EXCEPT ![s] = "write"] /\ UNCHANGED <<key, asked, lock, log, lost, bpc>>
Write(s) == spc[s] = "write" /\ Ask(s)

(* --- the body ---------------------------------------------------------- *)
Empty == /\ lost' = (lost \/ (log = "verdict" /\ ~KeepLog)) /\ log' = "empty"
Take(s) == /\ bpc[s] = "want" /\ LockFirst /\ lock = Nobody
           /\ lock' = s /\ Empty /\ bpc' = [bpc EXCEPT ![s] = "mark"]
           /\ UNCHANGED <<key, asked, spc>>
Mark(s) == /\ bpc[s] = "mark" /\ asked' = FALSE /\ bpc' = [bpc EXCEPT ![s] = "play"]
           /\ UNCHANGED <<key, lock, log, lost, spc>>
(* the wrong order: the mark goes while the lock is still free *)
MarkEarly(s) == /\ bpc[s] = "want" /\ ~LockFirst /\ asked' = FALSE
                /\ bpc' = [bpc EXCEPT ![s] = "late"]
                /\ UNCHANGED <<key, lock, log, lost, spc>>
TakeLate(s) == /\ bpc[s] = "late" /\ lock = Nobody /\ lock' = s /\ Empty
               /\ bpc' = [bpc EXCEPT ![s] = "play"]
               /\ UNCHANGED <<key, asked, spc>>
Play(s) == /\ bpc[s] = "play" /\ log' = "verdict" /\ bpc' = [bpc EXCEPT ![s] = "end"]
           /\ UNCHANGED <<key, asked, lock, lost, spc>>
Release(s) == /\ bpc[s] = "end" /\ lock' = Nobody /\ bpc' = [bpc EXCEPT ![s] = "done"]
              /\ UNCHANGED <<key, asked, log, lost, spc>>

Ended == \A s \in Starts : spc[s] = "done" /\ bpc[s] \in {"none", "done"}
Done == Ended /\ UNCHANGED vars

Step(s) == \/ Look(s) \/ Write(s) \/ Take(s) \/ Mark(s) \/ MarkEarly(s) \/ TakeLate(s) \/ Play(s) \/ Release(s)
Next == (\E s \in Starts : Step(s)) \/ Done
Spec == Init /\ [][Next]_vars /\ \A s \in Starts : WF_vars(Step(s))

(* Never two bodies of the same run at once: the second would replay what the first proves. *)
OneRun == ~(\A s \in Starts : bpc[s] \in {"want", "late", "mark", "play"})

(* A verdict written is never lost to the next run. *)
VerdictKept == ~lost

(* Every start ends, and a run was played. *)
Termination == <>(Ended /\ log = "verdict")
=============================================================================
