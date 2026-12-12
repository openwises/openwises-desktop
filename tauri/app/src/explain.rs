//! Plain-language explanations (中文 / English) for the technical reasons the
//! connect steps produce. The card and 一键诊断 show one language only; the raw
//! reason goes into 「技术详情」/ desktop.log for support.

/// Reason codes the centre shows to administrators (docs/desktop-api.md
/// "Diagnostics report"). Unknown codes are dropped by the centre.
#[allow(dead_code)]
pub const CODES: [&str; 15] = ["signin_expired", "token_invalid", "seat_inactive", "seat_expired", "node_offline", "node_unreachable",
    "ssh_port_closed", "ssh_auth_failed", "tunnel_down", "dns_failed", "network_blocked", "proxy_detected", "time_skew", "app_outdated", "unknown"];

/// The reason code of a raw technical reason (same rules as `reason`).
pub fn code(raw: &str) -> &'static str {
    let r = raw.to_ascii_lowercase();
    if r.contains("intercepted") || r.contains("proxy_") || r.contains("socks_") || r.contains("local proxy") { return "proxy_detected"; }
    if r.contains("signin_required") || r.contains("sign_in_required") || r.contains("refresh_failed") || r.contains("not signed in") { return "signin_expired"; }
    if r.contains("invalid_token") || r.contains("insufficient_scope") { return "token_invalid"; }
    if r.contains("expired") && (r.contains("seat") || r.contains("subscription")) { return "seat_expired"; }
    if let Some(i) = r.find("websocket_upgrade_refused_http_") {
        let code: String = r[i + 31..].chars().take_while(|c| c.is_ascii_digit()).collect();
        return match code.as_str() { "502" | "503" | "504" => "node_offline", "404" => "tunnel_down", "409" | "410" => "tunnel_down", _ => "node_unreachable" };
    }
    if r.contains("dns") || r.contains("failed to lookup") || r.contains("name or service not known") || r.contains("no such host") || r.contains("could not resolve") { return "dns_failed"; }
    if r.contains("clock") || r.contains("time_skew") || r.contains("not yet valid") { return "time_skew"; }
    if r.contains("centre:") || r.contains("reach centre") { return "network_blocked"; }
    if r.contains("tls_failed") { return "network_blocked"; }
    if r.contains("node sent nothing") || r.contains("node ended the channel") || r.contains("node closed the channel") || r.contains("node channel") { return "tunnel_down"; }
    if r.contains("permission denied") || r.contains("publickey") || r.contains("auth_failed") || r.contains("key_missing") || r.contains("key_permissions") { return "ssh_auth_failed"; }
    if r.contains("connectionrefused") || r.contains("connection refused") || r.contains("direct ssh port") { return "ssh_port_closed"; }
    if r.contains("handshake_timeout") || r.contains("io_timedout") || r.contains("timed out") || r.contains("timeout") || r.contains("no ssh banner") || r.contains("no answer") { return "node_unreachable"; }
    if r.contains("not found") && r.contains("ssh") { return "app_outdated"; }
    "unknown"
}

/// The reason code of a connect result state (ConnectResult.state).
pub fn state_code(state: &str, detail: &str) -> &'static str {
    match state {
        "ready" => "unknown",
        "not_ready" | "pending" | "unavailable" => "seat_inactive",
        "expired" => "seat_expired",
        "needs_ssh_key" | "key_missing" | "key_permissions" | "auth_failed" => "ssh_auth_failed",
        "ssh_missing" => "app_outdated",
        "host_key_mismatch" | "host_key_changed" => "network_blocked",
        _ => code(detail),
    }
}

/// One sentence for a raw reason (e.g. "channel: websocket_upgrade_refused_http_503 …").
pub fn reason(raw: &str, zh: bool) -> String {
    let r = raw.to_ascii_lowercase();
    let pick = |a: &str, b: &str| if zh { a.to_string() } else { b.to_string() };
    if r.contains("intercepted") {
        return pick("连接被本机的代理或安全软件拦截。请把 openwises.com 设为直连，或关闭代理软件的 TUN 模式后重试。",
                    "The connection is intercepted by proxy or security software on this computer. Set openwises.com to direct or turn off TUN mode, then try again.");
    }
    if let Some(i) = r.find("websocket_upgrade_refused_http_") {
        let code: String = r[i + 31..].chars().take_while(|c| c.is_ascii_digit()).collect();
        return match code.as_str() {
            "503" | "502" | "504" => pick(&format!("节点暂时无法接通 SSH（HTTP {code}），请稍后重试或联系节点主人。"), &format!("The node cannot reach its SSH service right now (HTTP {code}). Try again later or contact the node owner.")),
            "401" | "403" => pick(&format!("节点拒绝了这次连接（HTTP {code}），请重试；仍不行请联系客服。"), &format!("The node refused this connection (HTTP {code}). Try again; contact support if it persists.")),
            "404" => pick("节点没有开启连接通道（HTTP 404），请联系节点主人。", "The node has no connection channel (HTTP 404). Contact the node owner."),
            "409" | "410" => pick(&format!("连接凭证已失效（HTTP {code}），请重试。"), &format!("The connection ticket expired (HTTP {code}). Try again.")),
            _ => pick(&format!("节点拒绝了这次连接（HTTP {code}）。"), &format!("The node refused this connection (HTTP {code})."))
        };
    }
    if r.contains("centre:") || r.contains("centre ") && r.contains("network") {
        return pick("暂时连不上 OpenWises 主站，请检查网络后重试。", "Can't reach the OpenWises site right now. Check your network and try again.");
    }
    if (r.contains("proxy_tcp_failed_") || r.contains("socks_tcp_failed_")) && (r.contains("connectionrefused") || r.contains("timedout")) {
        let a = crate::tunnel::system_proxy_down().or_else(|| crate::tunnel::dead_proxies().first().cloned());
        return match a {
            Some(a) => pick(&format!("本机代理软件（{a}）没有运行，已改用直连。"), &format!("The local proxy software ({a}) is not running; using a direct connection.")),
            None => pick("本机代理软件没有运行，已改用直连。", "The local proxy software is not running; using a direct connection."),
        };
    }
    if r.contains("10055") || r.contains("no buffer space") || r.contains("wsaenobufs") {
        return pick("这台电脑的网络暂时不可用（系统连接资源不足，常见于代理软件刚退出）。已自动重试；仍不行请重启代理软件或电脑。",
                    "This computer's network is briefly unavailable (out of connection resources, common right after proxy software quits). Retried automatically; if it persists, restart the proxy software or the computer.");
    }
    if r.contains("proxy_connect_refused") || r.contains("proxy_tcp_failed") || r.contains("proxy_closed") || r.contains("proxy_read") || r.contains("proxy_write") {
        return pick("系统代理没有放行这次连接。请检查代理设置，或把 openwises.com 设为直连后重试。", "The system proxy did not let this connection through. Check the proxy settings or set openwises.com to direct, then try again.");
    }
    if r.contains("socks_") {
        return pick("本机 SOCKS 代理（如 v2rayN）没有放行这次连接。", "The local SOCKS proxy (e.g. v2rayN) did not let this connection through.");
    }
    if r.contains("tls_failed") {
        return pick("加密连接没有建立，可能被安全软件的 HTTPS 扫描拦截。请暂时关闭 HTTPS 扫描后重试。", "The secure connection could not be set up; HTTPS scanning in security software may be blocking it. Turn it off and try again.");
    }
    if r.contains("handshake_timeout") || r.contains("io_timedout") || r.contains("timed out") || r.contains("timeout") {
        return pick("连到节点超时，网络较慢或被拦截。请稍后重试。", "Connecting to the node timed out; the network is slow or blocked. Try again shortly.");
    }
    if r.contains("node sent nothing") || r.contains("node ended the channel") || r.contains("node closed the channel") {
        return pick("节点通道打开了，但节点没有回应。请稍后重试或联系节点主人。", "The node channel opened but the node did not answer. Try again later or contact the node owner.");
    }
    if r.contains("no ssh banner") || r.contains("no answer") {
        return pick("没有收到节点的回应，请稍后重试。", "No answer from the node. Try again shortly.");
    }
    if r.contains("ssh exit") {
        return pick("本机的 SSH 程序没能完成连接。请到 设置 → 帮助 → 一键诊断，把报告发给客服。", "The SSH program on this computer could not finish the connection. Run Settings → Help → Run diagnosis and send the report to support.");
    }
    if r.contains("connectionrefused") || r.contains("connection refused") {
        return pick("对方拒绝连接（端口未开放或软件未运行）。", "The connection was refused (the port is closed or the program is not running).");
    }
    if r.contains("not found") && r.contains("ssh") {
        return pick("这台电脑没有安装 OpenSSH 客户端。Windows：设置 → 系统 → 可选功能 → 添加「OpenSSH 客户端」。", "The OpenSSH client is not installed. Windows: Settings → System → Optional features → add “OpenSSH Client”.");
    }
    pick("连接没有完成，请重试；仍不行请发诊断报告给客服。", "The connection did not complete. Try again; if it persists, send the diagnosis report to support.")
}

/// Name of a diagnosis step in the user's language.
pub fn step(step: &str, zh: bool) -> String {
    let s = step.trim();
    let (a, b): (&str, &str) = match s {
        "ssh" => ("SSH 程序", "SSH program"),
        "ssh-keyscan" => ("主机密钥工具", "Host-key tool"),
        "app key" => ("连接密钥", "Connection key"),
        "reach centre" => ("连接 OpenWises 主站", "Reach the OpenWises site"),
        "seat workspace (centre)" => ("席位工作区", "Seat workspace"),
        "key registered for seat" => ("密钥已登记到席位", "Key registered for the seat"),
        "reach node web host" => ("连接节点网址", "Reach the node web address"),
        "direct ssh port" => ("节点直连端口", "Node direct port"),
        "node channel (default)" => ("节点通道", "Node channel"),
        "node channel via local proxy" => ("节点通道（经本机代理）", "Node channel (via local proxy)"),
        "connect" => ("连接节点", "Connect to the node"),
        "preflight dirs" => ("应用数据目录", "App data folder"),
        "preflight disk" => ("磁盘空间", "Disk space"),
        "preflight os" => ("系统", "Operating system"),
        "preflight env" => ("系统环境变量", "System environment"),
        "preflight ssh" => ("SSH 程序", "SSH program"),
        "preflight key" => ("连接密钥", "Connection key"),
        "preflight clock" => ("系统时间", "System clock"),
        "preflight proxy" => ("代理软件", "Proxy software"),
        "preflight update" => ("更新", "Update"),
        _ => return s.to_string(),
    };
    if zh { a.into() } else { b.into() }
}

/// Builds the user-facing report (one language) from the technical lines
/// "[OK] step: detail" / "[FAIL] step: detail" / "[INFO] …" / "[✓] preflight id: …".
pub fn localize_report(raw: &[String], zh: bool) -> String {
    let mut out: Vec<String> = vec![if zh { "运行环境与连接检查：".into() } else { "Environment and connection check:".into() }];
    for l in raw {
        let Some(rest) = l.strip_prefix('[') else { continue };
        let Some((mark, body)) = rest.split_once("] ") else { continue };
        let (name, detail) = body.split_once(": ").unwrap_or((body, ""));
        let mark_l = mark.to_ascii_lowercase();
        let (icon, text) = if mark == "OK" || mark == "✓" {
            ("✓", String::new())
        } else if mark_l.contains("repaired") || mark.contains("已修复") {
            ("✓", if zh { "已自动修复".into() } else { "repaired automatically".into() })
        } else if mark_l.contains("skipped") || mark.contains("跳过") {
            ("·", if zh { "之前已通过，跳过".into() } else { "passed before, skipped".into() })
        } else if mark == "INFO" {
            if body.starts_with("proxy not running") {
                let addr = detail.trim();
                out.push(format!("i {}", if zh { format!("本机代理软件（{addr}）没有运行，已改用直连") } else { format!("Local proxy software ({addr}) is not running; direct is used") }));
            } else if body.contains("local proxy") || body.contains("本机代理") {
                let addr: String = detail.chars().filter(|c| c.is_ascii()).collect::<String>().trim().to_string();
                out.push(format!("i {}{}{addr}", if zh { "检测到本机代理软件" } else { "Local proxy software detected" }, if zh { "：" } else { ": " }));
            } else if body.contains("system proxy") {
                out.push(format!("i {}{}{}", if zh { "系统代理" } else { "System proxy" }, if zh { "：" } else { ": " }, detail.trim()));
            }
            continue;
        } else if mark_l.contains("warn") || mark.contains("注意") {
            ("!", reason(detail, zh))
        } else {
            ("✗", reason(detail, zh))
        };
        let label = step(name, zh);
        out.push(if text.is_empty() { format!("{icon} {label}") } else { format!("{icon} {label}{}{text}", if zh { "：" } else { ": " }) });
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    const CODES: &[&str] = &[
        "INTERCEPTED: x", "channel: websocket_upgrade_refused_http_503 x", "websocket_upgrade_refused_http_403", "websocket_upgrade_refused_http_404",
        "websocket_upgrade_refused_http_410", "websocket_upgrade_refused_http_418", "centre: network x", "proxy_connect_refused (HTTP/1.1 403)",
        "proxy_tcp_failed_ConnectionRefused", "proxy_tcp_failed_Uncategorized", "native ssh connect: (os error 10055)", "socks_connect_refused_5", "tls_failed", "handshake_timeout after 20000 ms", "websocket open via direct but the node sent nothing",
        "node closed the channel (code Some(1000))", "direct ssh: no answer", "ssh exit 255: no message", "ssh not found", "something new",
    ];
    fn has_cjk(s: &str) -> bool { s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) }
    #[test]
    fn every_reason_has_a_chinese_and_an_english_sentence_without_mixing() {
        for c in CODES {
            let zh = reason(c, true);
            let en = reason(c, false);
            assert!(has_cjk(&zh), "{c}: {zh}");
            assert!(!has_cjk(&en), "{c}: {en}");
            // No raw codes leak into the sentence.
            for raw in ["websocket_", "proxy_", "socks_", "tls_failed", "handshake_timeout", "INTERCEPTED", "exit 255"] { assert!(!zh.contains(raw) && !en.contains(raw), "{c} leaks {raw}"); }
        }
        assert!(reason("channel: websocket_upgrade_refused_http_503", true).contains("503"));
    }
    #[test]
    fn a_proxy_that_is_not_running_is_named_so() {
        for raw in ["proxy_tcp_failed_ConnectionRefused after 2046 ms", "socks_tcp_failed_TimedOut"] {
            assert!(reason(raw, true).contains("本机代理软件") && reason(raw, true).contains("没有运行，已改用直连"), "{raw}");
            assert!(!reason(raw, true).contains("没有放行"), "{raw}");
            assert!(reason(raw, false).contains("is not running"), "{raw}");
        }
        // A proxy that answered and refused is still "did not let it through".
        assert!(reason("proxy_connect_refused (HTTP/1.1 403)", true).contains("没有放行"));
        let rep = localize_report(&["[INFO] proxy not running: 127.0.0.1:10808".to_string()], true);
        assert!(rep.contains("本机代理软件（127.0.0.1:10808）没有运行，已改用直连") && !rep.contains('✗'));
        assert!(reason("ssh exit 255: native ssh connect: 由于系统缓冲区空间不足 (os error 10055)", true).contains("已自动重试"));
    }

    #[test]
    fn report_is_in_one_language() {
        let raw = vec!["[OK] reach centre: openwises.com:443".to_string(), "[FAIL] node channel (default): channel: websocket_upgrade_refused_http_503 after 900 ms".into(), "[已修复 / repaired] preflight key: new key".into(), "[INFO] 检测到本机代理软件 / local proxy software: socks5://127.0.0.1:10808".into()];
        let zh = localize_report(&raw, true);
        let en = localize_report(&raw, false);
        assert!(zh.contains("节点通道") && zh.contains("HTTP 503") && !zh.contains("[OK]") && !zh.contains("FAIL") && !zh.contains("node channel"));
        assert!(!has_cjk(&en) && en.contains("Node channel"));
    }
}

#[cfg(test)]
mod code_tests {
    use super::*;
    #[test]
    fn every_code_is_known_and_reasons_map() {
        for (raw, want) in [
            ("channel: INTERCEPTED (101 without cf-ray)", "proxy_detected"),
            ("channel: websocket_upgrade_refused_http_503 node", "node_offline"),
            ("channel: websocket_upgrade_refused_http_404", "tunnel_down"),
            ("ssh exit 255: Permission denied (publickey)", "ssh_auth_failed"),
            ("direct ssh: connection refused", "ssh_port_closed"),
            ("node channel (wss 443): no answer", "tunnel_down"),
            ("handshake_timeout", "node_unreachable"),
            ("centre: network", "network_blocked"),
            ("dns lookup failed", "dns_failed"),
            ("something else", "unknown"),
        ] { assert_eq!(code(raw), want, "{raw}"); assert!(CODES.contains(&code(raw))); }
        for st in ["not_ready", "pending", "auth_failed", "ssh_missing", "host_key_changed", "disconnected", "failed"] {
            assert!(CODES.contains(&state_code(st, "x")));
        }
    }
}
