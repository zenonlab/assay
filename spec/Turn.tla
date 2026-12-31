-------------------------------- MODULE Turn --------------------------------
\* counter-examples: TurnClearLate=AskedIsHeard TurnLookOnce=NeverRefused TurnMarkLate=NeverRefused
\* anchored-by: crates/assay/src/defects_queue.rs a_bench_waits_for_a_defect_of_the_queue_and_is_refused_beside_another_bench
\* covers: crates/assay/src/defects_queue.rs
(***************************************************************************)
(* The queue plays declared defects as a bench of its own (CONTRACT C41):  *)
(* a bench started meanwhile is never refused, and waits for ONE defect at *)
(* most.                                                                   *)
(*                                                                         *)
(* The queue removes an old request (`bench-waits`), writes its mark       *)
(* (`background-defects`), THEN takes `bench.lock`. Before each defect it  *)
(* looks at the request: there = it puts the target back and leaves. It    *)
(* releases the lock, THEN removes its mark. A bench that finds the lock   *)
(* busy looks at the mark: there = it writes its request and waits for the *)
(* release; absent = the run ended in between, the lock is asked again.    *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS N,          \* defects to play
          ClearFirst, \* TRUE = today: the old request leaves before the mark is written
          MarkFirst,  \* TRUE = today: the mark is written before the lock is taken
          Tries       \* 3 today: how often the bench asks for the lock

VARIABLES waits, mark, lock, qpc, left, bpc, tries, asked, after

vars == <<waits, mark, lock, qpc, left, bpc, tries, asked, after>>

(* A request left by a dead bench may be there. *)
Init == /\ waits \in BOOLEAN /\ mark = FALSE /\ lock = "free" /\ qpc = "clear" /\ left = N
        /\ bpc = "try" /\ tries = Tries /\ asked = FALSE /\ after = 0

Bench == <<bpc, tries, asked>>

(* --- the queue's run ----------------------------------------------------- *)
Clear == /\ qpc = "clear" /\ waits' = IF ClearFirst THEN FALSE ELSE waits
         /\ qpc' = IF MarkFirst THEN "mark" ELSE "take"
         /\ UNCHANGED <<mark, lock, left, after, Bench>>
Mark == /\ qpc = "mark" /\ mark' = TRUE
        /\ qpc' = IF MarkFirst THEN "take" ELSE "play"
        /\ UNCHANGED <<waits, lock, left, after, Bench>>
Take == /\ qpc = "take"
        /\ IF lock = "free"
           THEN lock' = "queue" /\ qpc' = IF ~ClearFirst THEN "late" ELSE IF MarkFirst THEN "play" ELSE "mark"
           ELSE qpc' = "unmark" /\ UNCHANGED lock
        /\ UNCHANGED <<waits, mark, left, after, Bench>>
Late == /\ qpc = "late" /\ waits' = FALSE /\ qpc' = "play"
        /\ UNCHANGED <<mark, lock, left, after, Bench>>
Play == /\ qpc = "play"
        /\ IF waits \/ left = 0
           THEN qpc' = "release" /\ UNCHANGED <<left, after>>
           ELSE left' = left - 1 /\ after' = (IF asked THEN after + 1 ELSE after) /\ UNCHANGED qpc
        /\ UNCHANGED <<waits, mark, lock, Bench>>
Release == /\ qpc = "release" /\ lock' = "free" /\ qpc' = "unmark"
           /\ UNCHANGED <<waits, mark, left, after, Bench>>
Unmark == /\ qpc = "unmark" /\ mark' = FALSE /\ qpc' = "end"
          /\ UNCHANGED <<waits, lock, left, after, Bench>>

(* --- a bench that starts --------------------------------------------------- *)
Queue == <<mark, qpc, left, after>>
Try == /\ bpc = "try" /\ tries' = tries - 1
       /\ IF lock = "free" THEN lock' = "bench" /\ waits' = FALSE /\ bpc' = "run"
                           ELSE bpc' = "look" /\ UNCHANGED <<lock, waits>>
       /\ UNCHANGED <<asked, Queue>>
Look == /\ bpc = "look" /\ bpc' = IF mark THEN "ask" ELSE IF tries = 0 THEN "refused" ELSE "try"
        /\ UNCHANGED <<waits, lock, tries, asked, Queue>>
Ask == /\ bpc = "ask" /\ waits' = TRUE /\ asked' = TRUE /\ bpc' = "sleep"
       /\ UNCHANGED <<lock, tries, Queue>>
Wake == /\ bpc = "sleep" /\ lock = "free" /\ bpc' = IF tries = 0 THEN "refused" ELSE "try"
        /\ UNCHANGED <<waits, lock, tries, asked, Queue>>
End == /\ bpc = "run" /\ lock' = "free" /\ bpc' = "end"
       /\ UNCHANGED <<waits, tries, asked, Queue>>

Done == /\ qpc = "end" /\ bpc \in {"end", "refused"} /\ UNCHANGED vars

Moves == Clear \/ Mark \/ Take \/ Late \/ Play \/ Release \/ Unmark \/ Try \/ Look \/ Ask \/ Wake \/ End
Next == Moves \/ Done
Spec == Init /\ [][Next]_vars /\ WF_vars(Moves)

(* The queue's defects never cost a bench its start. *)
NeverRefused == bpc # "refused"

(* Once a bench asked, no other defect starts. *)
AskedIsHeard == after = 0

Termination == <>(qpc = "end" /\ bpc = "end")
=============================================================================
