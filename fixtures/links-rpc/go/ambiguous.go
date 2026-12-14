// R5 A second registered GetDoc makes R1 ambiguous.
package links

import (
	"context"

	pb "example.invalid/gen/docs"
	"google.golang.org/grpc"
)

type secondServer struct{ pb.UnimplementedDocServiceServer }

func (d *secondServer) GetDoc(ctx context.Context, req *pb.Request) (*pb.Reply, error) {
	return &pb.Reply{}, nil
}

func registerSecond(s *grpc.Server) {
	pb.RegisterDocServiceServer(s, &secondServer{})
}
