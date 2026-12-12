#!/usr/bin/env python3
"""Test-only TCP proxy that adds a fixed one-way delay to every chunk (0.3.37 e2e: a slow link
where each SSH round trip takes about 2x the delay). Order is kept per direction. Stdlib only.
Usage: slow_proxy.py <listen_port> <target_port> <one_way_ms>
"""
import asyncio
import sys

LISTEN, TARGET, DELAY = int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]) / 1000.0


async def pump(reader, writer):
    q = asyncio.Queue()

    async def feed():
        loop = asyncio.get_running_loop()
        while True:
            b = await reader.read(65536)
            await q.put((loop.time() + DELAY, b))
            if not b:
                return

    async def drain():
        loop = asyncio.get_running_loop()
        while True:
            due, b = await q.get()
            wait = due - loop.time()
            if wait > 0:
                await asyncio.sleep(wait)
            if not b:
                try:
                    writer.write_eof()
                except (OSError, RuntimeError):
                    pass
                return
            writer.write(b)
            await writer.drain()

    try:
        await asyncio.gather(feed(), drain())
    except (ConnectionError, OSError):
        pass


async def handle(cr, cw):
    try:
        ur, uw = await asyncio.open_connection("127.0.0.1", TARGET)
    except OSError:
        cw.close()
        return
    print("conn", flush=True)
    await asyncio.gather(pump(cr, uw), pump(ur, cw))
    for w in (cw, uw):
        try:
            w.close()
        except OSError:
            pass


async def main():
    srv = await asyncio.start_server(handle, "127.0.0.1", LISTEN)
    async with srv:
        await srv.serve_forever()


asyncio.run(main())
