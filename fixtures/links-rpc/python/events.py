# T1 fan-out, T2 no consumer, T3 wrong topic, T4 dynamic topic,
# T5 pattern subscription, T6 lookalike.
from kafka import KafkaConsumer, KafkaProducer


def events(value, topic, cache):
    broker = "broker.invalid:9092"
    producer = KafkaProducer(bootstrap_servers=broker)
    producer.send("doc.created", value)
    producer.send("doc.archived", value)
    producer.send("doc.create", value)
    producer.send(topic, value)
    first = KafkaConsumer("doc.created", bootstrap_servers=broker)
    second = KafkaConsumer(bootstrap_servers=broker)
    second.subscribe(["doc.created"])
    patterns = KafkaConsumer(bootstrap_servers=broker)
    patterns.subscribe(pattern=r"^doc\..*")
    cache.subscribe("doc.created")
