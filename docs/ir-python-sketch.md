# Python lowering sketch (A5 review artifact)

Status: **review draft, A5.** No Python frontend code exists. This note shows how Python
lowers onto the A5 IR (`veryn-core::ir`, IMPLEMENTATION_PLAN.md §7.3) and says plainly where
it can't. The A13a frontend implements it later. IR examples use the real printer format
(`FunctionIr::to_text`). Value labels (`ws#0`) appear only in value-numbered output.

## Verdict

**Zero new variants.** Proposed for A10a: an `unwind` exception edge (a field on may-throw
instructions, or an equivalent block-level handler) and a caught-exception value source.
Both are language-neutral; TS `try/catch` needs them too.

Status below follows the lead's DECISION A5 (20261211T185455Z): zero new instruction,
terminator, or operand variants and zero new CFG edge kinds in A5. Whatever the IR can't
express conservatively lowers to `Unsupported` or `Terminator::Unknown`, so the function is
`Partial` and never reads as `Complete`.

| Construct | A5 lowering | Function coverage |
|---|---|---|
| `def` / `async def` | `FunctionIr`, params in declaration order | Complete |
| `if` / `raise` | `Branch`; `Call` + `Throw` | Complete |
| `await e` | Lowering of `e`, then `Await` | Complete |
| `self` | Ordinary parameter 0 (`Local`) | Complete |
| `try` / `except` / `finally` | `Terminator::Unknown(ExceptionHandling)` at the `try` | Partial |
| `with` / `async with` | `Terminator::Unknown(ScopedResource)` at the `with` | Partial |
| `f(k=v)` | `Unsupported NamedArgument(callee value if any, every argument value)`, opaque result | Partial |
| `f(*xs)`, `f(**kw)` | `Unsupported SpreadArgument(…)`, same operands | Partial |
| Parse error, panic, depth cap | Not lowered: `ModuleCoverage::not_lowered` | Unknown (§7.12) |

- The lead ruled that the exception-edge gap is language-neutral and therefore not the F6/A5
  invalidation trigger. A10a owns it: TS `try/catch/finally` needs the same edge, and §7.3
  already assigns it there.
- Python needs nothing beyond it. `with` becomes opaque `__enter__`/`__exit__` calls plus a
  `Branch` on `__exit__`'s result once the edge exists (example below).
- Plan gap: A13a lists `try/except/finally` and `with` lowering, but its prerequisites
  (A5–A9, D2, U10) don't include A10a, which owns exception edges.

## Mapping

| Python | IR | Notes |
|---|---|---|
| `def f(a, b)` / `async def` | `FunctionIr`, params in declaration order | Key per §7.2 (`C::m` for methods). |
| `self` / `cls` | Ordinary parameter 0 (a `Local`) | Never `Operand::This`, which is for implicit receivers only. Consequence for policy roles: `param:N` counts `self` at the definition, but `arg:N` at a bound call `obj.m(x)` does not. That is an A13a binding question, not an IR one. |
| `*args`, `**kwargs`, keyword-only params | Ordinary params, in declaration order | The values are opaque containers. How policy roles `param:i` count keyword-only params is open (item 4). |
| Default values | Evaluated in `<module>` (or the enclosing function) at `def` time | Not part of the function body. |
| `x = e`, `x := e` | `Assign` / the lowering of `e` | |
| `a.b` read / `a.b = v` | `FieldRead` / `FieldWrite` | `__getattr__`, descriptors, and properties are covered by assumption `A2-property-reads-pure` (item 3). |
| `d["k"]`, `d[i]` | `Unsupported ComputedRead/ComputedWrite` | Item keys and attributes are different namespaces. Lowering `d["k"]` to `FieldRead k` would equate `d["k"]` with `d.k` (item 2). |
| `f(a, b)` | `Call` with positional args | Callee resolution as in §7.3. Builtins are `Opaque(UnresolvedGlobal)`. |
| `obj.m(a)` | `Call` with `Opaque { MethodOnValue, receiver: obj }`, or `Import { member_path }` when `obj` is an import binding | The receiver is an operand, so it escapes and is clobbered like an argument. |
| `f(a, k=v)` / `f(*xs)`, `f(**kw)` | `Unsupported NamedArgument` / `SpreadArgument`, operands = the callee value if any (receiver or dynamic target), then every argument value | Argument-to-parameter binding is unknown without the callee's signature, so no guard or sink can match. The result is opaque, the operands escape and are clobbered, and the function is `Partial`. Cost: these become an unknown source (F5 unknown rate); whether A13a binds keywords against known guard and sink signatures is an A13a decision. Plan gap (lead): §7.7/CP1a want `Unknown(UnboundResource)` for a spread argument, but §7.3 has no marker; the lead raises it before A7b. |
| `(a, b)`, `[a, b]` | `Alloc Array` | Sink params bind (§7.7). |
| `{"k": v}` | `Alloc Object` + `Unsupported ComputedWrite` per key | Same namespace reason as subscripts. |
| `f"…{x}…"` | Non-literal string: `Unsupported Expression(x)` in A5 terms | Only literal strings are `Const`. How a non-literal string is represented without making the function `Partial` is open for TS template literals too (item 6). |
| `and` / `or` / `not` / `x if c else y` | Branches and a join (§7.3) | `not c` swaps the branch targets. |
| `if c:` | `Branch { cond: c }` | Truthiness can call `__bool__`/`__len__` (item 3). |
| `raise E(...)` | `Call` (opaque global `E`), then `Throw` | A bare `raise` appears only inside `except`, which is unsupported in Phase A. |
| `return` / fall-through | `Return(None)` / `Return(Some(v))` | |
| `await e` | Lowering of `e`, then `Await` | A suspension point. |
| `lambda`, nested `def`, comprehension | `Alloc Closure { func, captures }` | Captures are the enclosing function's locals. `nonlocal` rebinding is item 5. |
| Tuple unpacking, starred targets | `Unsupported Destructuring` | |
| `try`/`except`/`finally`, `with`, `async with` | `Terminator::Unknown(ExceptionHandling / ScopedResource)` | Needs exception edges (below). `async for` is `Unknown(ControlFlow)`. |
| `yield`, `global`, `nonlocal`, `exec`/`eval`, `match` | `Unsupported` (`Generator`, `ControlFlow`, `DynamicCode`) or function not lowered | As A13a lists. |
| Decorators | `Unknown(UnmodeledDecorator)` on entrypoints (existing cause) | Not an IR concern. |

## Examples

### `def`, attribute read, `await`

```python
# src/ws.py
from app.db import db
from app.auth import require_admin

async def rename(user, ws_id, name):
    ws = await db.load_workspace(ws_id)
    await require_admin(user, ws)
    await db.execute("UPDATE workspaces SET name = %s WHERE id = %s", (name, ws.id))
```

```
fn src/ws.py::rename [d=0] (user, ws_id, name) complete
bb0:
  %t0 = call import("app.db").db.load_workspace(ws_id) @loader/"db.load_workspace"#0
  ws = await %t0
  %t1 = call import("app.auth").require_admin(user, ws) @guard/"require_admin"#0
  %t2 = await %t1
  %t3 = proj ws.id
  %t4 = alloc array [name, %t3]
  %t5 = call import("app.db").db.execute("UPDATE workspaces SET name = %s WHERE id = %s", %t4) @sink/"db.execute"#0
  %t6 = await %t5
  return
```

This is the same shape as the TS f03 golden (`ir::tests::F03_TEXT`). Value numbering gives
`ws#0`, and `ws#0.id@0` at the sink when the policy marks the guard and loader transparent.

### `if` / `raise`

```python
def delete(user, doc):
    if not user.is_admin:
        raise PermissionError("forbidden")
    doc.delete()
```

```
fn src/docs.py::delete [d=0] (user, doc) complete
bb0:
  %t0 = proj user.is_admin
  branch %t0 -> bb2, bb1
bb1:
  %t1 = call opaque.global().PermissionError("forbidden") @call/"PermissionError"#0
  throw %t1
bb2:
  %t2 = call opaque.method(doc).delete() @call/"doc.delete"#0
  return
```

`not` swaps the targets: the raising block is the `else_` successor. A guard written as an
inline check like this is a `Branch` on a value, not a policy guard call. Whether A6 can
learn facts from branch conditions is an A6 question, not an IR one.

### Keyword arguments (conservative)

```python
def update(user, ws):
    require_admin(user, ws=ws)
    ws.save()
```

```
fn src/ws.py::update [d=0] (user, ws) partial
bb0:
  %t0 = unsupported NamedArgument(user, ws)
  %t1 = call opaque.method(ws).save() @call/"ws.save"#0
  return
```

The guard call doesn't survive as a `Call`, so it can never establish a fact. `user` and
`ws` escape and are clobbered, and the function is `Partial`. Nothing here can be proven,
which is the intended outcome until A13a binds keywords against known guard signatures
(item 4).

### `try` / `except`: why it waits for exception edges

```python
def handler(user, doc):
    try:
        require_owner(user, doc)
    except PermissionError:
        log("denied")
    doc.save()
```

- In the A5 IR a call that throws leaves the function (§7.3). Lowered straight-line, this
  reads as "the guard returned, then `doc.save()`". That is wrong: when the guard raises,
  the exception is caught and `doc.save()` still runs without the fact.
- A faithful lowering needs an edge from every may-throw instruction in the `try` body to
  the handler, carrying the exception value into `except … as e`.
- §7.3 gives this edge to A10a for TypeScript. A10a must choose its representation: an
  optional unwind target on `Call` (a field), a block-level handler, or a new terminator.
  The same choice serves Python, with no Python-specific semantics:

  ```
  ; with A10a exception edges (illustrative; not A5 IR)
  bb0:
    %t0 = call import("app.auth").require_owner(user, doc) @guard/"require_owner"#0  unwind bb1
    goto bb2
  bb1:                                   ; except PermissionError (match is opaque: any handler may run)
    %t1 = call opaque.global().log("denied") @call/"log"#0
    goto bb2
  bb2:
    %t2 = call opaque.method(doc).save() @call/"doc.save"#0
    return
  ```

- **A5 lowering:** the `try` ends its block with `Terminator::Unknown(ExceptionHandling)`.
  The function is `Partial`.

**Semantics the A10a `unwind` edge must carry.** An edge that value numbering and MUST
analysis ignore is unsound: the handler would be unreachable, and its state would be the
join identity. The handler's entry state must be the **meet over every may-throw point** of
the covered blocks. At each point, apply that instruction's kills and none of its gens. A
guard that raises has killed whatever it kills, but has not established its fact.

**Why the two encodings available today are rejected.**
- *Branch after the call* (`call …; branch %opaque -> handler, next`): the handler edge
  leaves after the call, so the guard's fact flows into the handler as if the guard had
  succeeded.
- *Branch before the call* (`branch %opaque -> handler, call_block`): the handler edge
  leaves before the call, so the call's kills (clobbers, escapes, `await` invalidation) are
  missing on the handler path.
- Both give edges only to calls. Attribute reads, arithmetic, subscripts, and implicit
  `__bool__` calls can raise too.

**Caught-exception binding** (`except E as e`, TS `catch (e)`): open for A10a. In A5 it
doesn't arise, because `try` is `Unknown`. No new value source is added now.

### `with`: why it waits too

```python
def guarded(user, doc):
    with contextlib.suppress(PermissionError):
        require_owner(user, doc)
    doc.save()
```

- `__exit__` runs on every path out of the body. It can **swallow** the exception: here a
  raising guard is suppressed and `doc.save()` runs without the fact.
- A straight-line lowering would read as "the guard returned" and could produce a false
  `EstablishedUnderModel`.
- With A10a edges, it lowers like this (illustrative; `unwind` is not A5 IR). The `%t*`
  operands passed to `__exit__` stand for the exception type, value, and traceback, whose
  binding A10a defines:

  ```
  ; with A10a exception edges (illustrative; not A5 IR)
  fn src/docs.py::guarded [d=0] (user, doc)
  bb0:
    %t0 = unsupported Expression()            ; value of the builtin PermissionError: a free-variable read (open item 7)
    %m = call import("contextlib").suppress(%t0) @call/"suppress"#0
    %t1 = call opaque.method(%m).__enter__() @call/"__enter__"#0
    %t2 = call import("app.auth").require_owner(user, doc) @guard/"require_owner"#0  unwind bb1
    %t3 = call opaque.method(%m).__exit__(null, null, null) @call/"__exit__"#0
    goto bb3
  bb1:                                        ; body raised: __exit__ decides
    %t4 = call opaque.method(%m).__exit__(%et, %ev, %tb) @call/"__exit__"#1
    branch %t4 -> bb3, bb2                    ; truthy = swallowed
  bb2:
    throw %ev
  bb3:
    %t5 = call opaque.method(doc).save() @call/"doc.save"#0
    return
  ```

  On the path bb0 → bb1 → bb3, the guard raised and `doc.save()` still runs, so MUST
  analysis loses the fact at bb3, as it should. In general, `with E as x:` lowers using only
  existing variants plus the edge:
  1. `%m = <E>`.
  2. `x = call opaque.method(%m).__enter__()`.
  3. The body, every may-throw instruction with an unwind edge to an exit block.
  4. The exit block: `%s = call opaque.method(%m).__exit__(…)`, then
     `branch %s -> after_with, rethrow`. `rethrow` ends in `throw` of the exception value.
  5. On normal completion: `call opaque.method(%m).__exit__(null, null, null)`, then
     `goto after_with`.

  Both `__exit__` calls are opaque, so `%m` and everything escaped are clobbered. The
  receiver-pattern sink binding that A13a proposes (`with conn.cursor() as cur:
  cur.execute(…)`) works through `x`'s value.
- **A5 lowering:** `Terminator::Unknown(ScopedResource)` at the `with`, so the function is
  `Partial`. `async with` adds
  `Await` after the `__aenter__`/`__aexit__` calls once edges exist, and is `Unknown` until
  then.

## Open items (for the lead)

1. **`Terminator::Unknown` hides the rest of the function.** Under the A5 decision, `try` and
   `with` end their block with `Unknown`. Code after them becomes unreachable in the CFG,
   so a sink there (for example the `doc.save()` above) yields no obligation at all. The only
   trace is the function's `Partial` coverage, which is not a pass, but which is also not an
   obligation-level `Unknown`. Before CP1, A6b/A7 must decide how to surface this: for
   example, every sink-like call in a function with an `Unknown` terminator becomes an
   `Unknown(UnsupportedConstruct)` obligation, reachable or not. This is the same for TS.
2. **Item keys vs attributes.** `Field` is opaque text, and JS `o["k"]` equals `o.k`. Python
   needs a separate namespace for item keys before literal subscripts can be precise. One
   option is a `Field` that carries a namespace (a type change, not an instruction variant).
   Until then, subscripts are `Unsupported`.
3. **Implicit hooks.** `__bool__`, `__len__`, `__eq__`, `__getattr__`, and descriptors run
   user code during branches, comparisons, and attribute reads. `A2-property-reads-pure`
   covers attribute reads. Truthiness and comparison hooks need a new assumption ID (an
   evidence change, not an IR change), or must be lowered as opaque calls.
4. **Keyword binding.** Policy roles (`arg:1`, `param:0`) are positional. Binding keywords
   needs the callee's signature: from policy for guards and sinks, from A12 summaries for
   local functions. Until then, keyword or star calls stay `Unsupported`.
5. **Closure rebinding.** A closure that rebinds a captured local (`nonlocal x`, or a JS
   arrow function assigning an outer `let`) changes that local's value when the closure
   runs. §7.4 models capture as an escape of the current value only. Rebinding of the
   variable itself is not modeled in A5 value numbering. It is the same gap for TS.
6. **Non-literal strings.** §7.3 says a template literal with `${}` is "`Const`-less, flagged
   `NonLiteralString`", but the A5 variant set has no such flag. Lowering it as
   `Unsupported` makes the function `Partial`. A7b should decide, for both languages.
7. **Free-variable reads.** §7.3 operands are `Local`, `Const`, and `This`. Nothing denotes
   the *value* of a binding that is not a local of the function: an import binding used as
   a value (`f(db)`, `suppress(PermissionError)`), a builtin or global, a module-level
   variable, or, inside a closure, a captured outer variable. Callee position is covered
   (`Callee::Import`, `Opaque(UnresolvedGlobal)`); value position is not. This is the same
   for TS (`f(db)`, `console`, captured `let`). Options for the lead:
   - (a) lower such reads as `unsupported Expression()`, which is conservative but makes
     most functions `Partial`;
   - (b) a free-binding local kind, initialized at entry to an opaque value (a `LocalName`
     type change, not an instruction variant);
   - (c) an operand for free bindings (a new operand variant).

   The A5 code takes no position. The examples here use (a).
