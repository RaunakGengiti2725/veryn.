# R5 A second registered GetDoc makes R1 ambiguous.
require 'grpc'
require_relative 'docs_services_pb'

class Second < Docs::DocService::Service
  def get_doc(req, call)
  end
end

def register_second(server)
  server.handle(Second)
end
