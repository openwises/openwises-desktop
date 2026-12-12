// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // ssh ProxyCommand mode (「在 VS Code 中打开」): no window, stdio only.
    let args: Vec<String> = std::env::args().collect();
    // ssh ProxyCommand for the node channel (Windows fallback): pipes stdio to
    // the app's local channel port, so ssh.exe never touches a TCP socket itself.
    // Release gate (test VMs): `--selftest keygen <dir>` / `--selftest run <dir> <host> <port> <user>`.
    // 0.3.40: `--build-commit` prints the commit this binary was built from (gates check it).
    if args.get(1).map(String::as_str) == Some("--build-commit") {
        println!("{}", option_env!("OW_BUILD_COMMIT").unwrap_or("unknown"));
        std::process::exit(0);
    }
    if args.get(1).map(String::as_str) == Some("--selftest") {
        std::process::exit(openwises_desktop_lib::selftest_main(&args[2..]));
    }
    // Built-in SSH client as an `ssh -T` stand-in (folder sync, forwards, one-shot commands).
    if args.get(1).map(String::as_str) == Some("--native-ssh") {
        std::process::exit(openwises_desktop_lib::native_ssh_main(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("--stdio-bridge") {
        std::process::exit(openwises_desktop_lib::stdio_bridge_main(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("--ssh-proxy") {
        std::process::exit(openwises_desktop_lib::ssh_proxy_main(&args[2..]));
    }
    openwises_desktop_lib::run()
}
