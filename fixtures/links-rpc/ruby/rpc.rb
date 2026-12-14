# R1 GetDoc, R2 ListDocs, R3 wrong method, R4 wrong service,
# R6 dynamic method, R7 unregistered implementation, R8 lookalike.
require 'grpc'
require_relative 'docs_services_pb'

class DocImpl < Docs::DocService::Service
  def get_doc(req, call)
  end

  def list_docs(req, call)
  end
end

class Unregistered < Docs::DocService::Service
  def delete_doc(req, call)
  end
end

def register(server)
  server.handle(DocImpl)
end

def calls(req, name, cache)
  host = 'svc.invalid:50051'
  stub = Docs::DocService::Stub.new(host, :this_channel_is_insecure)
  users = Docs::UserService::Stub.new(host, :this_channel_is_insecure)
  stub.get_doc(req)
  stub.list_docs(req)
  stub.delete_doc(req)
  users.get_doc(req)
  stub.public_send(name, req)
  cache.get_doc(req)
end
