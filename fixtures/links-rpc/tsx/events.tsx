// T1 fan-out, T2 no consumer, T3 wrong topic, T4 dynamic topic,
// T5 pattern subscription, T6 lookalike.
import { Kafka } from "kafkajs";

function events(messages, topic, cache) {
  const kafka = new Kafka({ brokers: ["broker.invalid:9092"] });
  const producer = kafka.producer();
  producer.send({ topic: "doc.created", messages });
  producer.send({ topic: "doc.archived", messages });
  producer.send({ topic: "doc.create", messages });
  producer.send({ topic: topic, messages });
  const first = kafka.consumer({ groupId: "first" });
  const second = kafka.consumer({ groupId: "second" });
  const patterns = kafka.consumer({ groupId: "patterns" });
  first.subscribe({ topic: "doc.created" });
  second.subscribe({ topics: ["doc.created"] });
  patterns.subscribe({ topic: /^doc\..*/ });
  cache.subscribe({ topic: "doc.created" });
}
