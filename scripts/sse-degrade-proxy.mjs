import fs from "node:fs";
import http from "node:http";

function argument(name, fallback = null) {
  const prefix = `--${name}=`;
  const entry = process.argv.find((value) => value.startsWith(prefix));
  return entry ? entry.slice(prefix.length) : fallback;
}

const listenPort = Number(argument("listen"));
const upstreamPort = Number(argument("upstream"));
const eventLog = argument("log");

if (!Number.isInteger(listenPort) || !Number.isInteger(upstreamPort) || !eventLog) {
  console.error("用法：node scripts/sse-degrade-proxy.mjs --listen=PORT --upstream=PORT --log=FILE");
  process.exit(2);
}

const server = http.createServer((request, response) => {
  const pathname = (request.url ?? "/").split("?")[0];
  if (pathname === "/api/client/events") {
    fs.appendFileSync(eventLog, "events=404\n");
    response.writeHead(404, {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
    });
    response.end('{"error":"实时事件入口不可用"}');
    return;
  }

  const upstream = http.request(
    {
      hostname: "127.0.0.1",
      port: upstreamPort,
      path: request.url,
      method: request.method,
      headers: { ...request.headers, host: `127.0.0.1:${upstreamPort}` },
    },
    (upstreamResponse) => {
      response.writeHead(upstreamResponse.statusCode ?? 502, upstreamResponse.headers);
      upstreamResponse.pipe(response);
    },
  );
  upstream.on("error", () => {
    if (!response.headersSent) {
      response.writeHead(502, { "content-type": "application/json; charset=utf-8" });
    }
    response.end('{"error":"上游暂不可用"}');
  });
  request.pipe(upstream);
});

server.listen(listenPort, "127.0.0.1", () => {
  console.log("SSE 降级代理已就绪");
});

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => server.close(() => process.exit(0)));
}
