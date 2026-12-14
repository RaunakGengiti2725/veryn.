// R5 A second registered GetDoc makes R1 ambiguous.
import { Server } from "@grpc/grpc-js";
import { DocServiceService } from "./gen/docs_grpc_pb";

function registerSecond(getDoc) {
  const server = new Server();
  server.addService(DocServiceService, {
    getDoc: getDoc,
  });
}
