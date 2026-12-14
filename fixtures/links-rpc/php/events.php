<?php
// T1 fan-out, T2 no consumer, T3 wrong topic, T4 dynamic topic,
// T5 pattern subscription, T6 lookalike.
use RdKafka\Producer;
use RdKafka\KafkaConsumer;

function publish(Producer $rk, $name, $payload) {
    $created = $rk->newTopic("doc.created");
    $archived = $rk->newTopic("doc.archived");
    $wrong = $rk->newTopic("doc.create");
    $dynamic = $rk->newTopic($name);
    $created->produce(RD_KAFKA_PARTITION_UA, 0, $payload);
    $archived->produce(RD_KAFKA_PARTITION_UA, 0, $payload);
    $wrong->produce(RD_KAFKA_PARTITION_UA, 0, $payload);
    $dynamic->produce(RD_KAFKA_PARTITION_UA, 0, $payload);
}

function listen(KafkaConsumer $first, KafkaConsumer $second, KafkaConsumer $patterns, $cache) {
    $first->subscribe(["doc.created"]);
    $second->subscribe(["doc.created"]);
    $patterns->subscribe(['^doc\..*']);
    $cache->subscribe(["doc.created"]);
}
