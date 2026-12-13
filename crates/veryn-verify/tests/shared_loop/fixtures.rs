//! Inert synthetic loop sources, one small file per case. Nothing here is
//! executed. Paths, imports and the policy are the straight-line ones.
use crate::straight::Case;

pub const STABLE_LOOP: Case = Case {
    name: "L01 stable_loop",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, channels) {
  requirePublisher(user, doc);
  for (const _channel of channels) {
    publish(doc);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, channels):
    require_publisher(user, doc)
    for _channel in channels:
        publish(doc)
",
};

pub const WHILE_STABLE: Case = Case {
    name: "L02 while_stable",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, n) {
  requirePublisher(user, doc);
  let i = n;
  while (i) {
    publish(doc);
    i = user;
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, n):
    require_publisher(user, doc)
    i = n
    while i:
        publish(doc)
        i = user
",
};

pub const BACK_EDGE_UNRELATED: Case = Case {
    name: "L03 back_edge_unrelated",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, n) {
  requirePublisher(user, doc);
  let last = n;
  for (const channel of n) {
    last = channel;
  }
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, n):
    require_publisher(user, doc)
    last = n
    for channel in n:
        last = channel
    publish(doc)
",
};

/// The original L02 text: the `<` is not lowered yet, so the owner is a gap.
pub const WHILE_BINARY: Case = Case {
    name: "L02x while_binary_operator",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, n) {
  requirePublisher(user, doc);
  let i = 0;
  while (i < n) {
    publish(doc);
    i = i + 1;
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, n):
    require_publisher(user, doc)
    i = 0
    while i < n:
        publish(doc)
        i = i + 1
",
};

/// The original L03 text: the `+` is not lowered yet, so the owner is a gap.
pub const BACK_EDGE_BINARY: Case = Case {
    name: "L03x back_edge_binary_operator",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, channels) {
  requirePublisher(user, doc);
  let count = 0;
  for (const channel of channels) {
    count = count + 1;
  }
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, channels):
    require_publisher(user, doc)
    count = 0
    for channel in channels:
        count = count + 1
    publish(doc)
",
};

pub const LOOP_REBOUND: Case = Case {
    name: "L04 loop_rebound",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, queue) {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = item;
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = item
",
};

pub const REBOUND_PARAM: Case = Case {
    name: "L04b rebound_param",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, queue, draft) {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(doc);
    doc = draft;
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, queue, draft):
    require_publisher(user, doc)
    for item in queue:
        publish(doc)
        doc = draft
",
};

pub const REBOUND_BEFORE_SINK: Case = Case {
    name: "L05 rebound_before_sink",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, queue) {
  requirePublisher(user, doc);
  for (const item of queue) {
    doc = item;
    publish(doc);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        doc = item
        publish(doc)
",
};

pub const REBOUND_PARAM_BEFORE_SINK: Case = Case {
    name: "L05b rebound_param_before_sink",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, queue, draft) {
  requirePublisher(user, doc);
  for (const item of queue) {
    doc = draft;
    publish(doc);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, queue, draft):
    require_publisher(user, doc)
    for item in queue:
        doc = draft
        publish(doc)
",
};

pub const BODY_GUARD_ONLY: Case = Case {
    name: "L06 body_guard_only",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, channels) {
  for (const channel of channels) {
    requirePublisher(user, doc);
  }
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, channels):
    for channel in channels:
        require_publisher(user, doc)
    publish(doc)
",
};

pub const BREAK_BEFORE_GUARD: Case = Case {
    name: "L07 break_before_guard",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, channels) {
  for (const channel of channels) {
    if (channel) {
      break;
    }
    requirePublisher(user, doc);
  }
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, channels):
    for channel in channels:
        if channel:
            break
        require_publisher(user, doc)
    publish(doc)
",
};

pub const NESTED_INNER_GUARD: Case = Case {
    name: "L08 nested_inner_guard",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, xs, ys) {
  for (const a of xs) {
    for (const b of ys) {
      requirePublisher(user, doc);
    }
    publish(doc);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, xs, ys):
    for a in xs:
        for b in ys:
            require_publisher(user, doc)
        publish(doc)
",
};

pub const PER_TRIP: Case = Case {
    name: "L09 per_trip",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, channels) {
  for (const channel of channels) {
    requirePublisher(user, doc);
    publish(doc);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, channels):
    for channel in channels:
        require_publisher(user, doc)
        publish(doc)
",
};

pub const CONTINUE_GUARDED: Case = Case {
    name: "L10 continue_guarded",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, channels) {
  for (const channel of channels) {
    if (channel) {
      continue;
    }
    requirePublisher(user, doc);
    publish(doc);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, channels):
    for channel in channels:
        if channel:
            continue
        require_publisher(user, doc)
        publish(doc)
",
};

pub const PER_TRIP_REBOUND: Case = Case {
    name: "L11 per_trip_rebound",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, queue) {
  for (const item of queue) {
    requirePublisher(user, doc);
    publish(doc);
    doc = item;
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, queue):
    for item in queue:
        require_publisher(user, doc)
        publish(doc)
        doc = item
",
};

pub const SINK_FIRST: Case = Case {
    name: "L12 sink_first",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, channels) {
  for (const channel of channels) {
    publish(doc);
    requirePublisher(user, doc);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, channels):
    for channel in channels:
        publish(doc)
        require_publisher(user, doc)
",
};

pub const ELEMENT_UNCHECKED: Case = Case {
    name: "L13 element_unchecked",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, queue) {
  requirePublisher(user, doc);
  for (const item of queue) {
    publish(item);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, queue):
    require_publisher(user, doc)
    for item in queue:
        publish(item)
",
};

pub const ELEMENT_CHECKED: Case = Case {
    name: "L14 element_checked",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, queue) {
  for (const item of queue) {
    requirePublisher(user, item);
    publish(item);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, queue):
    for item in queue:
        require_publisher(user, item)
        publish(item)
",
};

pub const TARGET_AFTER_LOOP: Case = Case {
    name: "L15 target_after_loop",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, queue) {
  for (const item of queue) {
    requirePublisher(user, item);
  }
  publish(item);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, queue):
    for item in queue:
        require_publisher(user, item)
    publish(item)
",
};

pub const TARGET_SHADOW: Case = Case {
    name: "L16 target_shadow",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, checks) {
  for (const requirePublisher of checks) {
    requirePublisher(user, doc);
    publish(doc);
  }
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, checks):
    for require_publisher in checks:
        require_publisher(user, doc)
        publish(doc)
",
};

pub const CASES: [&Case; 20] = [
    &STABLE_LOOP,
    &WHILE_STABLE,
    &BACK_EDGE_UNRELATED,
    &WHILE_BINARY,
    &BACK_EDGE_BINARY,
    &LOOP_REBOUND,
    &REBOUND_PARAM,
    &REBOUND_BEFORE_SINK,
    &REBOUND_PARAM_BEFORE_SINK,
    &BODY_GUARD_ONLY,
    &BREAK_BEFORE_GUARD,
    &NESTED_INNER_GUARD,
    &PER_TRIP,
    &CONTINUE_GUARDED,
    &PER_TRIP_REBOUND,
    &SINK_FIRST,
    &ELEMENT_UNCHECKED,
    &ELEMENT_CHECKED,
    &TARGET_AFTER_LOOP,
    &TARGET_SHADOW,
];
