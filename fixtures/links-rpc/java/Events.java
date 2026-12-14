// T1 fan-out, T2 no consumer, T3 wrong topic, T4 dynamic topic,
// T5 pattern subscription, T6 lookalike.
import org.springframework.kafka.annotation.KafkaListener;
import org.springframework.kafka.core.KafkaTemplate;

class Events {
    KafkaTemplate<String, String> kafkaTemplate;
    interface Cache { void subscribe(String key); }

    void publish(String payload, String topic, Cache cache) {
        kafkaTemplate.send("doc.created", payload);
        kafkaTemplate.send("doc.archived", payload);
        kafkaTemplate.send("doc.create", payload);
        kafkaTemplate.send(topic, payload);
        cache.subscribe("doc.created");
    }

    @KafkaListener(topics = "doc.created")
    void first(String value) {}

    @KafkaListener(topics = "doc.created")
    void second(String value) {}

    @KafkaListener(topicPattern = "^doc\\..*")
    void pattern(String value) {}
}
