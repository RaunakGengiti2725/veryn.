# R5 A second registered GetDoc makes R1 ambiguous.
import docs_pb2_grpc


class Second(docs_pb2_grpc.DocServiceServicer):
    def GetDoc(self, request, context):
        pass


def register_second(server):
    docs_pb2_grpc.add_DocServiceServicer_to_server(Second(), server)
