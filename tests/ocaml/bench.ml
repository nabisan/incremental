open Core

let now () = Time_ns.Span.to_sec (Time_ns.to_span_since_epoch (Time_ns.now ()))

let lcg seed =
  let x = ref seed in
  fun n ->
    x := ((!x * 1103515245) + 12345) land 0x7fffffff;
    !x % n
;;

module Bench (I : sig
    val name : string
    val ops : int
    val recomputed : unit -> int
    val step : unit -> unit
  end) =
struct
  let () =
    let best = ref Float.infinity in
    let work = ref 0 in
    for _ = 1 to 7 do
      let r0 = I.recomputed () in
      let t = now () in
      for _ = 1 to I.ops do
        I.step ()
      done;
      best := Float.min !best (now () -. t);
      work := I.recomputed () - r0
    done;
    let tenths = !work * 10 / I.ops in
    printf
      "%-8s %8.0f ns/op %6d.%d recomputed/op\n"
      I.name
      (!best *. 1e9 /. Float.of_int I.ops)
      (tenths / 10)
      (tenths % 10)
  ;;
end

let chain () =
  let module I = Incremental.Make () in
  I.State.(set_max_height_allowed t 1100);
  let x = I.Var.create 0 in
  let n = ref (I.Var.watch x) in
  for _ = 1 to 1000 do
    n := I.map !n ~f:(fun v -> v + 1)
  done;
  let o = I.observe !n in
  I.stabilize ();
  let i = ref 0 in
  let module _ =
    Bench (struct
      let name = "chain"
      let ops = 1000
      let recomputed () = I.State.(num_nodes_recomputed t)

      let step () =
        incr i;
        I.Var.set x !i;
        I.stabilize ();
        ignore (Sys.opaque_identity (I.Observer.value_exn o))
      ;;
    end)
  in
  ()
;;

let fanin () =
  let module I = Incremental.Make () in
  let vs = Array.init 10_000 ~f:I.Var.create in
  let total =
    I.sum (Array.map vs ~f:I.Var.watch) ~zero:0 ~add:( + ) ~sub:( - )
  in
  let o = I.observe total in
  I.stabilize ();
  let rng = lcg 1 in
  let i = ref 0 in
  let module _ =
    Bench (struct
      let name = "fanin"
      let ops = 100_000
      let recomputed () = I.State.(num_nodes_recomputed t)

      let step () =
        incr i;
        I.Var.set vs.(rng (Array.length vs)) !i;
        I.stabilize ();
        ignore (Sys.opaque_identity (I.Observer.value_exn o))
      ;;
    end)
  in
  ()
;;

let book () =
  let module I = Incremental.Make () in
  let qty = Array.init 1000 ~f:I.Var.create in
  let notional =
    Array.mapi qty ~f:(fun px q -> I.map (I.Var.watch q) ~f:(fun q -> q * (10_000 + px)))
  in
  let total = I.sum notional ~zero:0 ~add:( + ) ~sub:( - ) in
  let o = I.observe total in
  I.stabilize ();
  let rng = lcg 2 in
  let i = ref 0 in
  let module _ =
    Bench (struct
      let name = "book"
      let ops = 100_000
      let recomputed () = I.State.(num_nodes_recomputed t)

      let step () =
        for _ = 1 to 10 do
          incr i;
          I.Var.set qty.(rng (Array.length qty)) !i
        done;
        I.stabilize ();
        ignore (Sys.opaque_identity (I.Observer.value_exn o))
      ;;
    end)
  in
  ()
;;

let bindflip () =
  let module I = Incremental.Make () in
  let flag = I.Var.create false in
  let base = I.Var.watch (I.Var.create 1) in
  let r =
    I.bind (I.Var.watch flag) ~f:(fun f ->
      let n = ref base in
      for k = 0 to 9 do
        n := I.map !n ~f:(fun v -> if f then v + k else v - k)
      done;
      !n)
  in
  let o = I.observe r in
  I.stabilize ();
  let f = ref false in
  let module _ =
    Bench (struct
      let name = "bindflip"
      let ops = 100_000
      let recomputed () = I.State.(num_nodes_recomputed t)

      let step () =
        f := not !f;
        I.Var.set flag !f;
        I.stabilize ();
        ignore (Sys.opaque_identity (I.Observer.value_exn o))
      ;;
    end)
  in
  ()
;;

let create () =
  let module I = Incremental.Make () in
  let module _ =
    Bench (struct
      let name = "create"
      let ops = 100_000
      let recomputed () = I.State.(num_nodes_recomputed t)

      let step () =
        let x = I.Var.create 1 in
        let o = I.observe (I.map (I.Var.watch x) ~f:(fun v -> v + 1)) in
        I.stabilize ();
        ignore (Sys.opaque_identity (I.Observer.value_exn o));
        I.Observer.disallow_future_use o
      ;;
    end)
  in
  ()
;;

let () =
  chain ();
  fanin ();
  book ();
  bindflip ();
  create ()
;;
