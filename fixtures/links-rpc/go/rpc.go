// R1 GetDoc, R2 ListDocs, R3 wrong method, R4 wrong service,
// R6 dynamic method (N/A), R7 unregistered implementation, R8 lookalike.
package links

import (
	"context"

	pb "example.invalid/gen/docs"
	"google.golang.org/grpc"
)

type docServer struct{ pb.UnimplementedDocServiceServer }

func (d *docServer) GetDoc(ctx context.Context, req *pb.Request) (*pb.Reply, error) {
	return &pb.Reply{}, nil
}

func (d *docServer) ListDocs(ctx context.Context, req *pb.Request) (*pb.Reply, error) {
	return &pb.Reply{}, nil
}

type unregistered struct{ pb.UnimplementedDocServiceServer }

func (u *unregistered) DeleteDoc(ctx context.Context, req *pb.Request) (*pb.Reply, error) {
	return &pb.Reply{}, nil
}

func register(s *grpc.Server) {
	pb.RegisterDocServiceServer(s, &docServer{})
}

type cache interface {
	GetDoc(context.Context, *pb.Request)
}

func calls(ctx context.Context, conn *grpc.ClientConn, req *pb.Request, local cache) {
	c := pb.NewDocServiceClient(conn)
	users := pb.NewUserServiceClient(conn)
	c.GetDoc(ctx, req)
	c.ListDocs(ctx, req)
	c.DeleteDoc(ctx, req)
	users.GetDoc(ctx, req)
	local.GetDoc(ctx, req)
}
