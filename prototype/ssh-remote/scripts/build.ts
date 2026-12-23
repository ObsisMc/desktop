// 编译两种架构的服务器执行器和本机端，收集到 dist/。Windows、Linux 用法相同：
//   deno run -A prototype/ssh-remote/scripts/build.ts
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = fileURLToPath(new URL("..", import.meta.url));
const exe = Deno.build.os === "windows" ? ".exe" : "";
const arches = ["x86_64", "aarch64"];

async function run(command: string, ...args: string[]) {
  const status = await new Deno.Command(command, {
    args,
    cwd: root,
    env: { CARGO_BUILD_JOBS: Deno.env.get("CARGO_BUILD_JOBS") ?? "2" },
  }).spawn().status;
  if (!status.success) Deno.exit(status.code);
}

const targets = arches.map((arch) => `${arch}-unknown-linux-musl`);
await run("rustup", "target", "add", ...targets);
await run(
  "cargo",
  "build",
  "--locked",
  "--release",
  "-p",
  "ora-remote-helper",
  ...targets.flatMap((target) => ["--target", target]),
);
await run(
  "cargo",
  "build",
  "--locked",
  "-p",
  "ora-remote-host",
  "-p",
  "ora-askpass",
  "--target-dir",
  "target/host",
);

const dist = path.join(root, "dist");
await Deno.mkdir(dist, { recursive: true });
const files = [
  ...arches.map((arch) => [
    `target/${arch}-unknown-linux-musl/release/ora-remote-helper`,
    `ora-remote-helper-${arch}`,
  ]),
  [`target/host/debug/ora-askpass${exe}`, `ora-askpass${exe}`],
];
for (const [from, to] of files) {
  // 先写新文件再换名：正在运行的旧程序不能直接覆盖。
  const temporary = path.join(dist, `${to}.new`);
  await Deno.copyFile(path.join(root, from), temporary);
  await Deno.rename(temporary, path.join(dist, to));
}
console.log(`已生成：${dist}`);
