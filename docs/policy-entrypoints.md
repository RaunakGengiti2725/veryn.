# Policy entrypoints

An `[[entrypoint]]` rule names the function whose sinks get obligations, with `match = { file, export }` or `match = { file, symbol }`. Sibling closures share one qualified symbol: every anonymous handler inside `registerRoutes` is `registerRoutes::<anon>`. A `symbol` that names more than one function gives `Unknown` (UnsupportedResolution) for each of them. To name one sibling, add its `disambiguator`, a non-negative integer:

```toml
[[entrypoint]]
match = { file = "src/routes/a.ts", symbol = "registerRoutes::<anon>", disambiguator = 1 }
principal = "param:0"
```

The key is allowed only together with `symbol`. A value that names no function matches nothing, so the sinks stay outside every entrypoint and are `Unknown`. The disambiguator is the function's ordinal in source order among siblings with the same symbol, so adding a sibling handler before it shifts every later ordinal. Recheck these rules after such an edit.
