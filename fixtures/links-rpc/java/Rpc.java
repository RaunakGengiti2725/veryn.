// R1 GetDoc, R2 ListDocs, R3 wrong method, R4 wrong service,
// R6 dynamic method (N/A), R7 unregistered implementation, R8 lookalike.
import docs.DocServiceGrpc;
import docs.UserServiceGrpc;
import docs.Request;
import docs.Reply;
import io.grpc.ManagedChannelBuilder;
import io.grpc.ServerBuilder;
import io.grpc.stub.StreamObserver;

class DocImpl extends DocServiceGrpc.DocServiceImplBase {
    @Override public void getDoc(Request req, StreamObserver<Reply> out) {}
    @Override public void listDocs(Request req, StreamObserver<Reply> out) {}
}

class Unregistered extends DocServiceGrpc.DocServiceImplBase {
    @Override public void deleteDoc(Request req, StreamObserver<Reply> out) {}
}

class Rpc {
    interface Cache { Reply getDoc(Request req); }

    void register() {
        ServerBuilder.forPort(50051).addService(new DocImpl());
    }

    void calls(Request req, Cache cache) {
        var ch = ManagedChannelBuilder.forTarget("svc.invalid:50051").build();
        var stub = DocServiceGrpc.newBlockingStub(ch);
        var users = UserServiceGrpc.newBlockingStub(ch);
        stub.getDoc(req);
        stub.listDocs(req);
        stub.deleteDoc(req);
        users.getDoc(req);
        cache.getDoc(req);
    }
}
