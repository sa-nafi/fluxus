#!/usr/bin/env python3
"""Synthetic loopback TCP load generator for benchmarking & soaking Fluxus."""

import argparse
import resource
import socket
import sys
import time


def raise_nofile(needed: int) -> None:
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if soft < needed:
        target = min(needed, hard)
        resource.setrlimit(resource.RLIMIT_NOFILE, (target, hard))


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Open synthetic idle or churning TCP sockets on loopback."
    )
    parser.add_argument(
        "--count",
        type=int,
        default=1000,
        help="Target number of active socket pairs (each pair = 2 kernel sockets).",
    )
    parser.add_argument(
        "--churn",
        action="store_true",
        help="Replace 25%% of connections every second to simulate socket churn.",
    )
    parser.add_argument(
        "--duration",
        type=int,
        default=60,
        help="Seconds to keep connections open (use 0 to run until Ctrl-C).",
    )
    args = parser.parse_args()

    pairs_target = max(1, args.count // 2)
    raise_nofile(pairs_target * 2 + 256)

    listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    listener.bind(("127.0.0.1", 0))
    listener.listen(min(pairs_target, 4096))
    host, port = listener.getsockname()

    conns: list[tuple[socket.socket, socket.socket]] = []

    def open_pair() -> None:
        client = socket.create_connection((host, port), timeout=5)
        server, _ = listener.accept()
        conns.append((client, server))

    try:
        for _ in range(pairs_target):
            open_pair()
        print(
            f"Opened {len(conns) * 2} loopback TCP sockets on 127.0.0.1:{port}",
            flush=True,
        )

        start = time.monotonic()
        churn_batch = max(1, pairs_target // 4)
        while args.duration == 0 or (time.monotonic() - start) < args.duration:
            time.sleep(1.0)
            if args.churn:
                for _ in range(churn_batch):
                    if not conns:
                        break
                    c, s = conns.pop(0)
                    c.close()
                    s.close()
                    open_pair()
    except KeyboardInterrupt:
        pass
    finally:
        for c, s in conns:
            c.close()
            s.close()
        listener.close()

    return 0


if __name__ == "__main__":
    sys.exit(main())
