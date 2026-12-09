open Core

let m = 997

let program ~expert seed =
  let module I = Incremental.Make () in
  let rng = Random.State.make [| seed |] in
  let r n = Random.State.int rng n in
  let table = Queue.create () in
  let vars = Queue.create () in
  let leaks = Hashtbl.create (module Int) in
  let observers = Queue.create () in
  let experts = Queue.create () in
  let cut (type a) e : a I.Cutoff.t = if e then I.Cutoff.of_equal phys_equal else I.Cutoff.never in
  let cs e = if e then "e" else "n" in
  let push n e =
    I.set_cutoff n (cut e);
    Queue.enqueue table n
  in
  let get i = Queue.get table i in
  let pick () =
    let n = Queue.length table in
    if n > 4 && r 2 = 0 then n - 1 - r 4 else r n
  in
  let op fmt = printf ("> " ^^ fmt ^^ "\n") in
  let even x = x % 2 = 0 in
  let stats () =
    let s = I.State.t in
    printf
      "stats %d %d %d %d %d %d %d %d %d\n"
      (I.State.num_nodes_became_necessary s)
      (I.State.num_nodes_became_unnecessary s)
      (I.State.num_nodes_changed s)
      (I.State.num_nodes_created s)
      (I.State.num_nodes_invalidated s)
      (I.State.num_nodes_recomputed s)
      (I.State.num_nodes_recomputed_directly_because_one_child s)
      (I.State.num_nodes_recomputed_directly_because_min_height s)
      (I.State.num_var_sets s)
  in
  let var () =
    let v = r 100 in
    let e = Random.State.bool rng in
    op "var %d %s" v (cs e);
    let x = I.Var.create v in
    Queue.enqueue vars (Queue.length table, x);
    push (I.Var.watch x) e
  in
  let kids () =
    let n = 1 + r 5 in
    List.init n ~f:(fun _ -> pick ())
  in
  let ints l = String.concat ~sep:" " (List.map l ~f:Int.to_string) in
  let stabilize () =
    op "stabilize";
    I.stabilize ();
    Queue.iteri observers ~f:(fun i (o, alive) ->
      if !alive
      then (
        match I.Observer.value o with
        | Ok v -> printf "o%d = %d\n" i v
        | Error _ -> printf "o%d = inv\n" i));
    stats ()
  in
  let add_dep (x, acc, deps, _) a =
    let tag = a in
    let d =
      I.Expert.Dependency.create (get a) ~on_change:(fun v ->
        acc := ((!acc * 31) + v + tag) % m)
    in
    I.Expert.Node.add_dependency x d;
    deps := !deps @ [ d ]
  in
  let gen_expert () =
    match r 10 with
    | n when n < 4 ->
      let e = Random.State.bool rng in
      let k = kids () in
      op "expert %s %s" (cs e) (ints k);
      let acc = ref 0 in
      let x = I.Expert.Node.create (fun () -> !acc) in
      let entry = x, acc, ref [], Queue.length table in
      Queue.enqueue experts entry;
      List.iter k ~f:(add_dep entry);
      push (I.Expert.Node.watch x) e
    | n when n < 7 ->
      if not (Queue.is_empty experts)
      then (
        let i = r (Queue.length experts) in
        let ((_, _, _, below) as entry) = Queue.get experts i in
        if below > 0
        then (
          let a = r below in
          op "expdep %d %d" i a;
          add_dep entry a))
    | n when n < 9 ->
      if not (Queue.is_empty experts)
      then (
        let i = r (Queue.length experts) in
        let x, _, deps, _ = Queue.get experts i in
        if not (List.is_empty !deps)
        then (
          let j = r (List.length !deps) in
          op "exprm %d %d" i j;
          I.Expert.Node.remove_dependency x (List.nth_exn !deps j);
          deps := List.filteri !deps ~f:(fun k _ -> k <> j)))
    | _ ->
      if not (Queue.is_empty experts)
      then (
        let i = r (Queue.length experts) in
        let x, _, _, _ = Queue.get experts i in
        op "expstale %d" i;
        I.Expert.Node.make_stale x)
  in
  let gen () =
    match if expert then r 110 else r 100 with
    | n when n >= 100 -> gen_expert ()
    | n when n < 8 -> var ()
    | n when n < 10 ->
      let v = r 100 in
      let e = Random.State.bool rng in
      op "const %d %s" v (cs e);
      push (I.const v) e
    | n when n < 20 ->
      let a = pick () in
      let mul = 1 + r 5 in
      let add = r 10 in
      let e = Random.State.bool rng in
      op "map %d %d %d %s" a mul add (cs e);
      push (I.map (get a) ~f:(fun x -> ((x * mul) + add) % m)) e
    | n when n < 27 ->
      let a = pick () in
      let b = pick () in
      let e = Random.State.bool rng in
      op "map2 %d %d %s" a b (cs e);
      push (I.map2 (get a) (get b) ~f:(fun x y -> ((x * 3) + y) % m)) e
    | n when n < 31 ->
      let e = Random.State.bool rng in
      let k = kids () in
      op "fold %s %s" (cs e) (ints k);
      let k = Array.of_list_map k ~f:get in
      push (I.array_fold k ~init:0 ~f:(fun acc x -> (acc + x) % m)) e
    | n when n < 35 ->
      let every = r 4 in
      let e = Random.State.bool rng in
      let k = kids () in
      let lossy = r 2 = 0 in
      op "%s %d %s %s" (if lossy then "ucount" else "usum") every (cs e) (ints k);
      let k = Array.of_list_map k ~f:get in
      let full_compute_every_n_changes = if every = 0 then None else Some every in
      push
        (I.unordered_array_fold
           ?full_compute_every_n_changes
           k
           ~init:0
           ~f:( + )
           ~update:
             (if lossy
              then Update (fun acc ~old_value ~new_value -> acc + new_value - old_value + 1)
              else F_inverse ( - )))
        e
    | n when n < 39 ->
      let c = pick () in
      let a = pick () in
      let b = pick () in
      let e = Random.State.bool rng in
      op "if %d %d %d %s" c a b (cs e);
      let t = I.map (get c) ~f:even in
      I.set_cutoff t (cut e);
      push (I.if_ t ~then_:(get a) ~else_:(get b)) e
    | n when n < 43 ->
      let c = pick () in
      let a = pick () in
      let b = pick () in
      let e = Random.State.bool rng in
      op "join %d %d %d %s" c a b (cs e);
      let a = get a in
      let b = get b in
      let t = I.map (get c) ~f:(fun x -> if even x then a else b) in
      I.set_cutoff t (cut e);
      push (I.join t) e
    | n when n < 47 ->
      let c = pick () in
      let a = pick () in
      let b = pick () in
      let e = Random.State.bool rng in
      op "bindsel %d %d %d %s" c a b (cs e);
      let a = get a in
      let b = get b in
      push (I.bind (get c) ~f:(fun x -> if even x then a else b)) e
    | n when n < 51 ->
      let c = pick () in
      let a = pick () in
      let e = Random.State.bool rng in
      op "bindmap %d %d %s" c a (cs e);
      let slot = ref None in
      Hashtbl.set leaks ~key:(Queue.length table) ~data:slot;
      let a = get a in
      push
        (I.bind (get c) ~f:(fun x ->
           let n = I.map a ~f:(fun y -> (y + x) % m) in
           I.set_cutoff n (cut e);
           slot := Some n;
           n))
        e
    | n when n < 54 ->
      let c = pick () in
      let a = pick () in
      let b = pick () in
      let e = Random.State.bool rng in
      op "bindnest %d %d %d %s" c a b (cs e);
      let slot = ref None in
      Hashtbl.set leaks ~key:(Queue.length table) ~data:slot;
      let a = get a in
      let b = get b in
      push
        (I.bind (get c) ~f:(fun x ->
           let inner =
             I.bind a ~f:(fun y ->
               let n = I.map b ~f:(fun z -> (x + y + z) % m) in
               I.set_cutoff n (cut e);
               slot := Some n;
               n)
           in
           I.set_cutoff inner (cut e);
           inner))
        e
    | n when n < 56 ->
      let a = pick () in
      let k = 2 + r 4 in
      let e = Random.State.bool rng in
      op "freeze %d %d %s" a k (cs e);
      push (I.freeze (get a) ~when_:(fun x -> x % k = 0)) e
    | n when n < 60 ->
      let live =
        Hashtbl.to_alist leaks
        |> List.filter ~f:(fun (_, s) -> Option.is_some !s)
        |> List.sort ~compare:(fun (a, _) (b, _) -> Int.compare a b)
      in
      if not (List.is_empty live)
      then (
        let b, slot = List.nth_exn live (r (List.length live)) in
        let mul = 1 + r 5 in
        let e = Random.State.bool rng in
        op "leak %d %d %s" b mul (cs e);
        push (I.map (Option.value_exn !slot) ~f:(fun x -> x * mul % m)) e)
    | n when n < 68 ->
      let a = if r 3 = 0 then pick () else Queue.length table - 1 in
      op "observe %d" a;
      let i = Queue.length observers in
      let o = I.observe (get a) in
      I.Observer.on_update_exn o ~f:(function
        | Initialized v -> printf "o%d init %d\n" i v
        | Changed (x, y) -> printf "o%d changed %d %d\n" i x y
        | Invalidated -> printf "o%d inv\n" i);
      Queue.enqueue observers (o, ref true)
    | n when n < 72 ->
      let a = pick () in
      op "onupdate %d" a;
      I.on_update (get a) ~f:(function
        | Necessary v -> printf "h%d necessary %d\n" a v
        | Changed (x, y) -> printf "h%d changed %d %d\n" a x y
        | Invalidated -> printf "h%d inv\n" a
        | Unnecessary -> printf "h%d unnecessary\n" a)
    | n when n < 75 ->
      let live =
        Queue.to_list observers
        |> List.filter_mapi ~f:(fun i (o, alive) -> Option.some_if !alive (i, o, alive))
      in
      if not (List.is_empty live)
      then (
        let i, o, alive = List.nth_exn live (r (List.length live)) in
        op "unobserve %d" i;
        I.Observer.disallow_future_use o;
        alive := false)
    | n when n < 90 ->
      let i, x = Queue.get vars (r (Queue.length vars)) in
      let v = r 100 in
      op "set %d %d" i v;
      I.Var.set x v
    | _ -> stabilize ()
  in
  printf "prog %d\n" seed;
  var ();
  var ();
  let message exn =
    match exn with
    | Invalid_argument _ -> "undefined"
    | _ ->
    match Exn.sexp_of_t exn with
    | Atom s | List (Atom s :: _) -> s
    | List _ -> "?"
  in
  let steps = 40 + r 40 in
  let rec loop i =
    match if i < steps then gen () else stabilize () with
    | () -> if i < steps then loop (i + 1)
    | exception exn ->
      eprintf "prog %d: %s\n%s\n" seed (Exn.to_string exn) (Printexc.get_backtrace ());
      printf "! %s\n" (message exn)
  in
  loop 0
;;

let () =
  let arg i d = if Array.length (Sys.get_argv ()) > i then Int.of_string (Sys.get_argv ()).(i) else d in
  let first = arg 1 0 in
  let expert = arg 3 0 = 1 in
  for seed = first to first + arg 2 300 - 1 do
    program ~expert seed
  done
;;
