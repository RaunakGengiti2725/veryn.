// T1 fan-out, T2 no consumer, T3 wrong topic, T4 dynamic topic,
// T5 pattern subscription, T6 lookalike.
using Confluent.Kafka;
using System.Threading.Tasks;

class Events
{
    interface Cache { void Subscribe(string key); }

    async Task Publish(IProducer<Null, string> producer, Message<Null, string> msg, string topic)
    {
        await producer.ProduceAsync("doc.created", msg);
        await producer.ProduceAsync("doc.archived", msg);
        await producer.ProduceAsync("doc.create", msg);
        await producer.ProduceAsync(topic, msg);
    }

    void Listen(IConsumer<Null, string> first, IConsumer<Null, string> second,
                IConsumer<Null, string> patterns, Cache cache)
    {
        first.Subscribe("doc.created");
        second.Subscribe("doc.created");
        patterns.Subscribe(@"^doc\..*");
        cache.Subscribe("doc.created");
    }
}
