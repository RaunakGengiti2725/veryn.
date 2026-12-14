// R5 A second registered GetDoc makes R1 ambiguous.
import docs.DocServiceGrpc;
import docs.Request;
import docs.Reply;
import io.grpc.ServerBuilder;
import io.grpc.stub.StreamObserver;

class Second extends DocServiceGrpc.DocServiceImplBase {
    @Override public void getDoc(Request req, StreamObserver<Reply> out) {}
}

class Ambiguous {
    void register() {
        ServerBuilder.forPort(50051).addService(new Second());
    }
}
