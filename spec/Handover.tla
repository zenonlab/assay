------------------------------ MODULE Handover ------------------------------
\* counter-examples: HandoverReadFirst=NoWishLost HandoverAskFirst=NoWishLost
\* anchored-by: crates/assay/src/detached.rs a_queue_goes_on_with_the_tree_a_bench_wanted_while_it_ran
\* covers: crates/assay/src/passes.rs crates/assay/src/detached.rs
(***************************************************************************)
(* A bench ends while an older tree's queue still runs (it may wait        *)
(* minutes for a remote machine): the queue it wants is played by the      *)
(* running process, never lost (CONTRACT C11).                             *)
(*                                                                         *)
(* A bench writes its wish (`background-next`), THEN asks the kernel       *)
(* whether `background.lock` is held: held = the running queue will read   *)
(* the wish; free = it starts a process itself. The running process plays, *)
(* releases the lock, THEN reads and removes the wish: one there = it goes *)
(* on with it, none = it exits. Benches come one after the other (they     *)
(* hold `bench.lock`). The service manager refuses a second process while  *)
(* the first one has not exited: that bench SAYS its tests wait.           *)
(* A project may let a wish end the older tree's remote call before its    *)
(* end (`remote-superseded`, C36): only a WRITTEN wish does (CallOff).     *)
(***************************************************************************)
EXTENDS Naturals

CONSTANTS N,            \* benches, 1..N, in this order
          ReleaseFirst, \* TRUE = today: the wish is read after the lock is released
          WishFirst     \* TRUE = today: the wish is written before the lock is asked

VARIABLES next,   \* the wish written, 0 = none
          lock,   \* TRUE = the queue's lock is held
          qpc,    \* the process: "off", "play", "read", "release", "exit"
          tree,   \* the bench whose tree the process plays
          bpc,    \* the current bench's step
          cur,    \* the current bench
          free,   \* what that bench read of the lock
          played, \* the benches whose queue was played
          said    \* the benches told that their tests wait

vars == <<next, lock, qpc, tree, bpc, cur, free, played, said>>

(* The queue of tree 0 runs already. *)
Init == /\ next = 0 /\ lock = TRUE /\ qpc = "play" /\ tree = 0
        /\ bpc = "begin" /\ cur = 1 /\ free = FALSE /\ played = {} /\ said = {}

(* --- the queue's process ------------------------------------------------ *)
Play == /\ qpc = "play" /\ played' = played \cup {tree}
        /\ qpc' = IF ReleaseFirst THEN "release" ELSE "read"
        /\ UNCHANGED <<next, lock, tree, bpc, cur, free, said>>
CallOff == /\ qpc = "play" /\ next # 0
           /\ qpc' = IF ReleaseFirst THEN "release" ELSE "read"
           /\ UNCHANGED <<next, lock, tree, bpc, cur, free, played, said>>
Release == /\ qpc = "release" /\ lock' = FALSE
           /\ qpc' = IF ReleaseFirst THEN "read" ELSE "exit"
           /\ UNCHANGED <<next, tree, bpc, cur, free, played, said>>
(* A wish read = taken; the lock is taken again before it is played. *)
Read == /\ qpc = "read" /\ next' = 0
        /\ IF next = 0
           THEN /\ qpc' = IF ReleaseFirst THEN "exit" ELSE "release"
                /\ UNCHANGED <<lock, tree>>
           ELSE /\ qpc' = "play" /\ tree' = next /\ lock' = TRUE
        /\ UNCHANGED <<bpc, cur, free, played, said>>
Exit == /\ qpc = "exit" /\ qpc' = "off"
        /\ UNCHANGED <<next, lock, tree, bpc, cur, free, played, said>>

(* --- a bench at its end -------------------------------------------------- *)
Wish == /\ cur <= N /\ bpc = (IF WishFirst THEN "begin" ELSE "asked")
        /\ next' = cur /\ bpc' = IF WishFirst THEN "wished" ELSE "decide"
        /\ UNCHANGED <<lock, qpc, tree, cur, free, played, said>>
Ask == /\ cur <= N /\ bpc = (IF WishFirst THEN "wished" ELSE "begin")
       /\ free' = ~lock /\ bpc' = IF WishFirst THEN "decide" ELSE "asked"
       /\ UNCHANGED <<next, lock, qpc, tree, cur, played, said>>
Decide == /\ cur <= N /\ bpc = "decide" /\ bpc' = "begin" /\ cur' = cur + 1
          /\ IF ~free
             THEN UNCHANGED <<next, lock, qpc, tree, said>>
             ELSE IF qpc = "off"
             THEN /\ qpc' = "play" /\ tree' = cur /\ lock' = TRUE /\ next' = 0
                  /\ UNCHANGED said
             ELSE /\ said' = IF lock THEN said ELSE said \cup {cur}
                  /\ UNCHANGED <<next, lock, qpc, tree>>
          /\ UNCHANGED <<free, played>>

Done == /\ cur > N /\ qpc = "off" /\ UNCHANGED vars

Next == Play \/ CallOff \/ Release \/ Read \/ Exit \/ Wish \/ Ask \/ Decide \/ Done
Spec == Init /\ [][Next]_vars /\ WF_vars(Play \/ CallOff \/ Release \/ Read \/ Exit \/ Wish \/ Ask \/ Decide)

(* Once everything ended, the LAST bench's queue was played, or the bench said that its tests wait: never a silent
   loss. (An earlier bench's wish may be replaced: its tests are in the queue the later one chose.) *)
NoWishLost == (cur > N /\ qpc = "off") => (N \in played \/ N \in said)

Termination == <>(cur > N /\ qpc = "off")
=============================================================================
