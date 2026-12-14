// T1 fan-out, T2 no consumer, T3 wrong topic, T4 dynamic topic,
// T5 pattern subscription (N/A), T6 lookalike.
package links

import "github.com/IBM/sarama"

type subscriptionCache interface {
	ConsumePartition(string, int32, int64)
}

func events(producer sarama.SyncProducer, first, second sarama.Consumer, topic string, cache subscriptionCache) {
	producer.SendMessage(&sarama.ProducerMessage{Topic: "doc.created"})
	producer.SendMessage(&sarama.ProducerMessage{Topic: "doc.archived"})
	producer.SendMessage(&sarama.ProducerMessage{Topic: "doc.create"})
	producer.SendMessage(&sarama.ProducerMessage{Topic: topic})
	first.ConsumePartition("doc.created", 0, sarama.OffsetNewest)
	second.ConsumePartition("doc.created", 0, sarama.OffsetNewest)
	cache.ConsumePartition("doc.created", 0, sarama.OffsetNewest)
}
