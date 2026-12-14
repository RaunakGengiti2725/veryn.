// R1 GetDoc, R2 ListDocs, R3 wrong method, R4 wrong service,
// R6 dynamic method, R7 unregistered implementation (N/A), R8 lookalike.
import { Server, credentials } from "@grpc/grpc-js";
import { DocServiceService, DocServiceClient, UserServiceClient } from "./gen/docs_grpc_pb";

function register(getDoc, listDocs) {
  const server = new Server();
  server.addService(DocServiceService, {
    getDoc: getDoc,
    listDocs,
  });
}

function calls(req, cb, name, cache) {
  const addr = "svc.invalid:50051";
  const client = new DocServiceClient(addr, credentials.createInsecure());
  const users = new UserServiceClient(addr, credentials.createInsecure());
  client.getDoc(req, cb);
  client.listDocs(req, cb);
  client.deleteDoc(req, cb);
  users.getDoc(req, cb);
  client[name](req, cb);
  cache.getDoc(req, cb);
}
