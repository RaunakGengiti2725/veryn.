# T1 fan-out, T2 no consumer, T3 wrong topic, T4 dynamic topic,
# T5 pattern subscription, T6 lookalike.
require 'rdkafka'

def events(topic, body, cache)
  config = Rdkafka::Config.new('bootstrap.servers': 'broker.invalid:9092', 'group.id': 'docs')
  producer = config.producer
  producer.produce(topic: 'doc.created', payload: body)
  producer.produce(topic: 'doc.archived', payload: body)
  producer.produce(topic: 'doc.create', payload: body)
  producer.produce(topic: topic, payload: body)
  first = config.consumer
  second = config.consumer
  patterns = config.consumer
  first.subscribe('doc.created')
  second.subscribe('doc.created')
  patterns.subscribe(/^doc\..*/)
  cache.subscribe('doc.created')
end
