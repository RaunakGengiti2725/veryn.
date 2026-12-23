# How to write a handler that veryn. can prove

A billing change needs permission to update the invoice named in the SQL
statement. The check and the write must agree on the user, the action and
the invoice. Choose the example that matches what your guard actually
checks. Changing a policy declaration cannot make a guard check a different
kind of value.

## When the guard checks a row

Here the caller passes the authenticated user as the first argument.
The policy names that argument as the principal with
`principal = "param:0"`. That is an assumption about the caller.
The analysis of this function does not establish where the caller got
the user or whether the caller authenticated them.

```ts
import { authorize } from "billing-auth";
import { loadInvoice, query } from "./db";

export async function changePlan(user, request) {
  const invoice = await loadInvoice(request.body.invoiceId);
  if (!invoice) return;
  authorize(user, invoice, "update");
  await query("UPDATE invoices SET plan = $1 WHERE id = $2", [request.body.plan, invoice.id]);
}
```

The [policy](policy.md) declares a synchronous guard that throws on
denial. It binds the first two arguments to the user and the row. The
guard handles both updates and deletes, so the literal `"update"` matters.
The SQL rule uses `invoices.id` as the key. The second SQL parameter is
the ID of the row passed to the guard.

```toml
[[loader]]
callee = { import = "./db", name = "loadInvoice" }
arity = 1
returns_row = { table = "invoices", key_arg = 0 }
```

Use this declaration only if the function reads a fresh row on every
call. The import here resolves to a single file, `db.ts`. A function that
returns a shared cached object does not meet the assumption.

In this example, calling `logRequest(request)` before loading the invoice
preserves the proof. The guard and the write still use the same freshly
loaded row. Replacing the early return with `if (invoice === null) return`
also preserves the proof. Choose the condition that handles the values
your loader can return.

These results are for TypeScript. In TSX, JavaScript and Python, the write
is `Unknown` if the ID and the new value come from the same object, as
`request.body.invoiceId` and `request.body.plan` do here. There, load by
`request.params.id` instead.

| Step | In this handler | Change that can prevent a proof |
| --- | --- | --- |
| Identify the user | Receive `user` as the authenticated first argument. | Save `const user = request.user` before an awaited load and rely on it afterward. |
| Describe the loader | Declare `loadInvoice` as shown above. | Call the same function without a loader declaration. |
| Check the loaded row | `authorize(user, invoice, "update")` | With `authorize(user, request.body.invoice, "update")`, the guard checks a different expression from the one used by the write. veryn. flags the write as `StaticCandidate`. |
| Name the action | `authorize(user, invoice, "update")` | `authorize(user, invoice, request.body.action)` |
| Keep the check in the handler | Call `authorize` directly. | Move the guard into `checkPlan(user, invoice)`. |
| Write immediately | Follow the check with `await query(...)`. | Insert `logInvoice(invoice)` or `await tick()` between them. |

## When the guard checks an ID

This handler uses `principal = "param:0.user"`. The guard accepts an ID
and checks it for the user on the request. The same local ID goes straight
into the write. Inserting `const invoice = await loadInvoice(id)` after
the check and switching the write to `invoice.id` changes what the analysis
must establish.

```ts
import { authorize } from "billing-auth";
import { query } from "./db";

export async function changePlan(request) {
  const id = request.params.id;
  authorize(request.user, id, "update");
  await query("UPDATE invoices SET plan = $1 WHERE id = $2", [request.body.plan, id]);
}
```

## Python is experimental

This Python example uses the ID form. The policy identifies the function
by symbol and the user by `param:0.user`.

```python
from billing_auth import authorize
from db import query

async def change_plan(request):
    invoice_id = request.params.id
    authorize(request.user, invoice_id, "update")
    await query("UPDATE invoices SET plan = $1 WHERE id = $2", [request.body.plan, invoice_id])
```

The Python write gets `EstablishedUnderModel` under this policy. Inserting
`await tick()` between the guard and the write changes the result to
`Unknown(MayMutation)`. The analysis cannot rule out a change during
the wait.

Read the result for the write. `EstablishedUnderModel` depends on the
declared policy and the [analysis assumptions](limits.md). `Unknown` means
veryn. could not decide whether the check protects the write. It does not
by itself report a missing check. A finding such as `StaticCandidate` is a
separate result to investigate.
