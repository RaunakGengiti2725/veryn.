use std::fs;
use std::path::Path;
use veryn_core::{canon::to_compact_document, id::RepoPath};
use veryn_lang::links::rpc::{self, Report};

const LANGUAGES: &[&str] = &[
    "typescript",
    "tsx",
    "javascript",
    "python",
    "go",
    "java",
    "csharp",
    "php",
    "ruby",
];

fn render_expected_toml(report: &Report) -> String {
    let mut out = String::from("schema = \"veryn.links-rpc-fixture/0\"\n");
    for s in &report.rpc_server {
        out.push_str(&format!(
            "\n[[rpc_server]]\nservice = {:?}\nmethod = {:?}\nat = {:?}\nstatus = {:?}\ncause = {:?}\n",
            s.service, s.method, s.at, s.status, s.cause
        ));
    }
    for c in &report.rpc_client {
        out.push_str(&format!(
            "\n[[rpc_client]]\nservice = {:?}\nmethod = {:?}\nat = {:?}\nstatus = {:?}\ncause = {:?}\n",
            c.service, c.method, c.at, c.status, c.cause
        ));
    }
    for p in &report.producer {
        out.push_str(&format!(
            "\n[[producer]]\ntopic = {:?}\nat = {:?}\nstatus = {:?}\ncause = {:?}\n",
            p.topic, p.at, p.status, p.cause
        ));
    }
    for c in &report.consumer {
        out.push_str(&format!(
            "\n[[consumer]]\ntopic = {:?}\nat = {:?}\nstatus = {:?}\ncause = {:?}\n",
            c.topic, c.at, c.status, c.cause
        ));
    }
    for l in &report.link {
        out.push_str(&format!(
            "\n[[link]]\nkind = {:?}\nfrom = {:?}\nto = {:?}\nkey = {:?}\nstatus = {:?}\n",
            l.kind, l.from, l.to, l.key, l.status
        ));
    }
    for u in &report.unmatched {
        out.push_str(&format!(
            "\n[[unmatched]]\nkind = {:?}\nfrom = {:?}\n",
            u.kind, u.from
        ));
    }
    out
}

fn scan_inline(entries: &[(&str, &str)]) -> Report {
    let owned: Vec<(RepoPath, Vec<u8>)> = entries
        .iter()
        .map(|(p, s)| {
            (
                RepoPath::new(p).expect("valid repo path"),
                s.as_bytes().to_vec(),
            )
        })
        .collect();
    let refs: Vec<(&RepoPath, &[u8])> = owned.iter().map(|(p, b)| (p, b.as_slice())).collect();
    rpc::scan(&refs)
}

#[test]
fn links_rpc_fixtures_match_expected() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/links-rpc");
    for &lang in LANGUAGES {
        let dir = root.join(lang);
        let expected = fs::read_to_string(dir.join("expected.toml"))
            .unwrap_or_else(|e| panic!("read {lang}/expected.toml: {e}"));
        let mut owned: Vec<(RepoPath, Vec<u8>)> = Vec::new();
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if name == "expected.toml" || !entry.file_type().unwrap().is_file() {
                continue;
            }
            let bytes = fs::read(entry.path()).unwrap();
            owned.push((RepoPath::new(&name).unwrap(), bytes));
        }
        owned.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let refs: Vec<(&RepoPath, &[u8])> = owned.iter().map(|(p, b)| (p, b.as_slice())).collect();
        let report = rpc::scan(&refs);
        assert_eq!(report.schema, "veryn.links-rpc/0");
        assert!(
            report.coverage.not_scanned.is_empty(),
            "{lang}: unexpected not_scanned: {:?}",
            report.coverage.not_scanned
        );
        let actual = render_expected_toml(&report);
        assert_eq!(actual, expected, "mismatch for fixture language {lang}");
    }
}

#[test]
fn links_rpc_lookalikes_yield_nothing() {
    let cases: &[(&str, &str)] = &[
        (
            "a.ts",
            r#"
class DocServiceServicer { getDoc() {} }
function f(obj, emitter, cache) {
  obj.getDoc({});
  emitter.send({ topic: "doc.created" });
  cache.subscribe({ topic: "doc.created" });
}
"#,
        ),
        (
            "a.tsx",
            r#"
class DocServiceServicer { getDoc() {} }
function f(obj, emitter, cache) {
  obj.getDoc({});
  emitter.send({ topic: "doc.created" });
  cache.subscribe({ topic: "doc.created" });
}
"#,
        ),
        (
            "a.js",
            r#"
class DocServiceServicer { getDoc() {} }
function f(obj, emitter, cache) {
  obj.getDoc({});
  emitter.send({ topic: "doc.created" });
  cache.subscribe({ topic: "doc.created" });
}
"#,
        ),
        (
            "a.py",
            r#"
class DocServiceServicer:
    def GetDoc(self, req, ctx):
        pass

class UnimportedBase(docs_pb2_grpc.DocServiceServicer):
    def GetDoc(self, req, ctx):
        pass

def f(obj, emitter, cache):
    obj.GetDoc({})
    emitter.send("doc.created", b"x")
    cache.subscribe("doc.created")
"#,
        ),
        (
            "a.go",
            r#"
package p
import "github.com/IBM/sarama"
type DocServiceServer struct{}
func (d *DocServiceServer) GetDoc() {}
type Emitter interface { SendMessage(*sarama.ProducerMessage); ConsumePartition(string, int32, int64) }
func f(e Emitter, local any) {
    e.SendMessage(&sarama.ProducerMessage{Topic: "doc.created"})
    e.ConsumePartition("doc.created", 0, sarama.OffsetNewest)
}
"#,
        ),
        (
            "A.java",
            r#"
class DocServiceImplBase {
    @Override public void getDoc() {}
}
class A {
    interface Emitter { void send(String topic, String payload); }
    interface Cache { void subscribe(String topic); }
    interface Plain { void getDoc(Object req); }
    void f(Plain obj, Emitter emitter, Cache cache, String p) {
        obj.getDoc(p);
        emitter.send("doc.created", p);
        cache.subscribe("doc.created");
    }
}
"#,
        ),
        (
            "A.cs",
            r#"
class DocServiceBase {
    public override string ToString() => "";
    public void GetDoc() {}
}
class A {
    void F(dynamic obj, dynamic emitter, dynamic cache) {
        obj.GetDoc();
        emitter.ProduceAsync("doc.created", null);
        cache.Subscribe("doc.created");
    }
}
"#,
        ),
        (
            "a.php",
            r#"<?php
class DocServiceImpl {
    public function GetDoc($req) {}
}
function f($obj, $emitter, $cache) {
    $obj->GetDoc([]);
    $t = $emitter->newTopic("doc.created");
    $t->produce(0, 0, "x");
    $cache->subscribe(["doc.created"]);
}
"#,
        ),
        (
            "a.rb",
            r#"
class DocServiceImpl
  def get_doc(req)
  end
end
def f(obj, emitter, cache)
  obj.get_doc(nil)
  emitter.produce(topic: 'doc.created', payload: 'x')
  cache.subscribe('doc.created')
end
"#,
        ),
    ];
    let report = scan_inline(cases);
    assert!(report.rpc_server.is_empty(), "{:?}", report.rpc_server);
    assert!(report.rpc_client.is_empty(), "{:?}", report.rpc_client);
    assert!(report.producer.is_empty(), "{:?}", report.producer);
    assert!(report.consumer.is_empty(), "{:?}", report.consumer);
    assert!(report.link.is_empty(), "{:?}", report.link);
    assert!(report.unmatched.is_empty(), "{:?}", report.unmatched);
}

#[test]
fn links_rpc_ambiguous_lists_every_candidate() {
    let report = scan_inline(&[
        (
            "s1.ts",
            r#"import { Server } from "@grpc/grpc-js";
import { DocServiceService } from "./gen/docs_grpc_pb";
const s = new Server();
s.addService(DocServiceService, { getDoc });
"#,
        ),
        (
            "s2.ts",
            r#"import { Server } from "@grpc/grpc-js";
import { DocServiceService } from "./gen/docs_grpc_pb";
const s = new Server();
s.addService(DocServiceService, { getDoc });
"#,
        ),
        (
            "c.ts",
            r#"import { credentials } from "@grpc/grpc-js";
import { DocServiceClient } from "./gen/docs_grpc_pb";
const c = new DocServiceClient("svc.invalid:50051", credentials.createInsecure());
c.getDoc(req, cb);
"#,
        ),
    ]);
    assert_eq!(report.link.len(), 2);
    assert!(report.link.iter().all(|l| l.status == "ambiguous"));
    assert!(report.unmatched.is_empty());
}

#[test]
fn links_rpc_topic_fanout_is_linked() {
    let report = scan_inline(&[(
        "events.ts",
        r#"import { Kafka } from "kafkajs";
const k = new Kafka({ brokers: ["broker.invalid:9092"] });
const p = k.producer();
const c1 = k.consumer({ groupId: "a" });
const c2 = k.consumer({ groupId: "b" });
p.send({ topic: "doc.created", messages: [] });
c1.subscribe({ topic: "doc.created" });
c2.subscribe({ topic: "doc.created" });
"#,
    )]);
    assert_eq!(report.link.len(), 2);
    assert!(
        report
            .link
            .iter()
            .all(|l| l.kind == "topic" && l.status == "linked")
    );
    assert!(report.unmatched.is_empty());
}

#[test]
fn links_rpc_unknown_never_links() {
    let report = scan_inline(&[
        (
            "rpc.py",
            r#"import docs_pb2_grpc
class Unreg(docs_pb2_grpc.DocServiceServicer):
    def GetDoc(self, req, ctx):
        pass
def f(ch, name):
    stub = docs_pb2_grpc.DocServiceStub(ch)
    getattr(stub, name)(None)
"#,
        ),
        (
            "events.py",
            r#"from kafka import KafkaProducer, KafkaConsumer
def f(topic):
    p = KafkaProducer(bootstrap_servers="broker.invalid:9092")
    p.send(topic, b"x")
    c = KafkaConsumer(bootstrap_servers="broker.invalid:9092")
    c.subscribe(pattern=r"^doc\..*")
"#,
        ),
    ]);
    assert_eq!(report.rpc_server.len(), 1);
    assert_eq!(report.rpc_server[0].status, "unknown");
    assert_eq!(report.rpc_server[0].cause, "UnresolvedRegistration");
    assert_eq!(report.rpc_client.len(), 1);
    assert_eq!(report.rpc_client[0].status, "unknown");
    assert_eq!(report.rpc_client[0].cause, "DynamicMethod");
    assert_eq!(report.producer.len(), 1);
    assert_eq!(report.producer[0].status, "unknown");
    assert_eq!(report.producer[0].cause, "DynamicTopic");
    assert_eq!(report.consumer.len(), 1);
    assert_eq!(report.consumer[0].status, "unknown");
    assert_eq!(report.consumer[0].cause, "PatternTopic");
    assert!(report.link.is_empty());
    assert!(report.unmatched.is_empty());
}

#[test]
fn links_rpc_wrong_service_method_topic_unmatched() {
    let report = scan_inline(&[
        (
            "rpc.ts",
            r#"import { Server, credentials } from "@grpc/grpc-js";
import { DocServiceService, DocServiceClient, UserServiceClient } from "./gen/docs_grpc_pb";
const s = new Server();
s.addService(DocServiceService, { getDoc });
const c = new DocServiceClient("svc.invalid:50051", credentials.createInsecure());
const u = new UserServiceClient("svc.invalid:50051", credentials.createInsecure());
c.deleteDoc(req, cb);
u.getDoc(req, cb);
"#,
        ),
        (
            "events.ts",
            r#"import { Kafka } from "kafkajs";
const k = new Kafka({ brokers: ["broker.invalid:9092"] });
const p = k.producer();
const c = k.consumer({ groupId: "a" });
p.send({ topic: "doc.archived", messages: [] });
p.send({ topic: "doc.create", messages: [] });
c.subscribe({ topic: "doc.created" });
"#,
        ),
    ]);
    assert!(report.link.is_empty());
    assert_eq!(report.unmatched.len(), 4);
    assert_eq!(
        report.unmatched.iter().filter(|u| u.kind == "rpc").count(),
        2
    );
    assert_eq!(
        report
            .unmatched
            .iter()
            .filter(|u| u.kind == "topic")
            .count(),
        2
    );
}

#[test]
fn links_rpc_output_is_deterministic() {
    let a = (
        "a.ts",
        r#"import { Server } from "@grpc/grpc-js";
import { DocServiceService } from "./gen/docs_grpc_pb";
const s = new Server();
s.addService(DocServiceService, { getDoc });
"#,
    );
    let b = (
        "b.ts",
        r#"import { credentials } from "@grpc/grpc-js";
import { DocServiceClient } from "./gen/docs_grpc_pb";
const c = new DocServiceClient("svc.invalid:50051", credentials.createInsecure());
c.getDoc(req, cb);
"#,
    );
    let r1 = scan_inline(&[a, b]);
    let r2 = scan_inline(&[b, a]);
    assert_eq!(to_compact_document(&r1), to_compact_document(&r2));
}

#[test]
fn links_rpc_sort_is_numeric_by_line() {
    let mut src = String::from(
        "import { Kafka } from \"kafkajs\";\n\
         const k = new Kafka({ brokers: [\"broker.invalid:9092\"] });\n\
         const p = k.producer();\n\n\n\n\n\n\
         p.send({ topic: \"t9\", messages: [] });\n\
         p.send({ topic: \"t10\", messages: [] });\n",
    );
    for _ in 0..89 {
        src.push('\n');
    }
    src.push_str("p.send({ topic: \"t100\", messages: [] });\n");
    let report = scan_inline(&[("events.ts", &src)]);
    let lines: Vec<&str> = report.producer.iter().map(|p| p.at.as_str()).collect();
    assert_eq!(
        lines,
        vec!["events.ts:9:1", "events.ts:10:1", "events.ts:100:1"]
    );
    let u_lines: Vec<&str> = report.unmatched.iter().map(|u| u.from.as_str()).collect();
    assert_eq!(
        u_lines,
        vec!["events.ts:9:1", "events.ts:10:1", "events.ts:100:1"]
    );
}

#[test]
fn links_rpc_coverage_lists_unscanned() {
    let report = scan_inline(&[
        ("Main.kt", "fun main() {}\n"),
        ("broken.ts", "function ( {\n"),
    ]);
    assert!(report.coverage.scanned.is_empty());
    assert_eq!(report.coverage.not_scanned.get("kotlin"), Some(&1));
    assert_eq!(report.coverage.not_scanned.get("typescript"), Some(&1));
}
