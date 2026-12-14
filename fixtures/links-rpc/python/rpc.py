# R1 GetDoc, R2 ListDocs, R3 wrong method, R4 wrong service,
# R6 dynamic method, R7 unregistered implementation, R8 lookalike.
import grpc
import docs_pb2_grpc


class DocServicer(docs_pb2_grpc.DocServiceServicer):
    def GetDoc(self, request, context):
        pass

    def ListDocs(self, request, context):
        pass


class Unregistered(docs_pb2_grpc.DocServiceServicer):
    def DeleteDoc(self, request, context):
        pass


def register(server):
    docs_pb2_grpc.add_DocServiceServicer_to_server(DocServicer(), server)


def calls(req, name, cache):
    channel = grpc.insecure_channel("svc.invalid:50051")
    stub = docs_pb2_grpc.DocServiceStub(channel)
    users = docs_pb2_grpc.UserServiceStub(channel)
    stub.GetDoc(req)
    stub.ListDocs(req)
    stub.DeleteDoc(req)
    users.GetDoc(req)
    getattr(stub, name)(req)
    cache.GetDoc(req)
