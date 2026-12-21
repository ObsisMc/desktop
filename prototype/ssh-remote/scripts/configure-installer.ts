// 只在打测试安装包之前运行：换成独立的名字和标识，与正式版 Ora 互不影响，并带上 dist/ 里的程序。
// 会直接改写 tauri.conf.json；在自己的工作树里用完后执行 git checkout apps/desktop/src-tauri/tauri.conf.json。
const file = new URL(
  "../../../apps/desktop/src-tauri/tauri.conf.json",
  import.meta.url,
);
const config = JSON.parse(await Deno.readTextFile(file));
config.productName = "Ora SSH Prototype";
config.identifier = "space.ora.desktop.sshprototype";
config.app.windows[0].title = "Ora SSH Prototype";
config.bundle.targets = ["nsis"];
config.bundle.resources = {
  "../../../prototype/ssh-remote/dist/": "ssh-remote/",
};
// 不接管正式版的 ora:// 链接，也不能被自动更新换成正式版。
config.plugins["deep-link"].desktop.schemes = ["ora-ssh-prototype"];
config.plugins.updater.endpoints = [];
await Deno.writeTextFile(file, `${JSON.stringify(config, null, 2)}\n`);
