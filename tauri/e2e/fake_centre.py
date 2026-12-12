#!/usr/bin/env python3
"""Test-only stand-in for the OpenWises centre (docs/desktop-api.md v1).

Implements the OAuth PKCE endpoints and the four desktop API reads with
synthetic data. The workspace document points at a throwaway local sshd.
Usage: fake_centre.py <port> <sshd_port> <sshd_user> <host_key.pub> <client_key.pub> <workspace_path>
"""
import re, base64
import hashlib
import json
import secrets
import sys
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT, SSHD_PORT, USER, HOST_PUB, CLIENT_PUB, WORKSPACE = sys.argv[1:7]
EMPTY = len(sys.argv) > 7 and sys.argv[7] == "empty"  # a new account without subscriptions
# "cold": a new computer. The workspace reports no key until COLD_REPORT_S after a registration
# (the node's periodic report), but POST .../ssh-key installs the key at once (node 1.0.18 /
# centre -15q) into COLD_AUTH_KEYS. COLD_PENDING=n: the first n registrations answer pending.
COLD = len(sys.argv) > 7 and sys.argv[7] == "cold"
OWNER = __import__("os").environ.get("FAKE_OWNER", "") == "1"
SHARER = __import__("os").environ.get("FAKE_SHARER", "") or ("deployed" if OWNER else "")
# 0.3.35: FAKE_CHANNEL=ws://host:port/c -> the node has no public SSH address; connects go
# through the node channel (e2e/fake_channel.py), like a node behind NAT.
CHANNEL = __import__("os").environ.get("FAKE_CHANNEL", "")
SHARER_STATE = {"plans": [], "rev": 1, "on_sale": 0}
PENDING = []
# 0.3.45 (centre 87): FAKE_ASSIGN_ONLY=1 -> the node already has an assign-only plan (no price, never
# on sale). Save edits by name and keeps the others; publish refs [] tries every plan and is refused
# (all or nothing) while an assign-only plan is among them, like the centre.
if __import__("os").environ.get("FAKE_ASSIGN_ONLY", "") == "1":
    SHARER_STATE["plans"] = [{"ref": "a1", "name": "手动份额 1", "family": "claude", "ai_category": "Claude", "seats": 1, "period": "month", "price_minor": 0, "currency": "USD",
                              "enabled": False, "max_seats_total": 0, "sold": 1, "assign_only": True, "limits": {"h5_usd": None, "week_usd": None}}]


def kris_sharer():
    own = lambda iid, no, online, city: {"instance_id": iid, "node_no": no, "name": "node", "online": online, "deployed": True, "version": "1.0.22", "update_available": False,
        "upstream": {"connected": online, "providers": [], "sellable_seats": 0}, "plans": {"count": 0, "on_sale": 0}, "seats": {"sold": 1, "total": 4},
        "steps": {"deployed": True, "upstream": online, "plans": False}, "location": {"country": "VN", "name_en": city, "city_id": "vn-hanoi"}, "suggested_city_id": None, "test": False,
        "label": "VN %s #%d" % (city, no)}
    return {"nodes": [own("i1", 3, True, "Hanoi"), own("i19", 19, False, "Hanoi"), own("i7", 7, False, "Hanoi")], "fees_help": CENTRE + "/help/fees#sharer"}


def sharer():
    if OWNER:
        return kris_sharer()
    up = SHARER in ("upstream", "selling")
    return {"nodes": [{"instance_id": "i9", "node_no": 9, "name": "Mac mini", "online": True, "deployed": True, "version": "1.0.18", "update_available": False,
                       "upstream": {"connected": up, "providers": [{"family": "claude", "plan": "max", "accounts": 1, "signed_in": 1}] if up else [], "sellable_seats": 4 if up else 0},
                       "plans": {"count": len(SHARER_STATE["plans"]), "on_sale": SHARER_STATE["on_sale"] or (2 if SHARER == "selling" else 0)},
                       "seats": {"sold": 0, "total": 4}, "steps": {"deployed": True, "upstream": up, "plans": SHARER == "selling"},
                       "location": SHARER_STATE.get("location"), "suggested_city_id": None if SHARER_STATE.get("location") else "jp-tokyo", "test": False,
                       "label": ("%s %s #9" % (SHARER_STATE["location"]["country"], SHARER_STATE["location"]["name_en"])) if SHARER_STATE.get("location") else "No location #9"}],
            "fees_help": CENTRE + "/help/fees#sharer"}
COLD_STATE = {"fp": "", "at": 0, "pending": int(__import__("os").environ.get("COLD_PENDING", "0"))}


def fp(pub_path):
    blob = open(pub_path).read().split()[1]
    return "SHA256:" + base64.b64encode(hashlib.sha256(base64.b64decode(blob)).digest()).decode().rstrip("=")


HOST_FP, CLIENT_FP = fp(HOST_PUB), fp(CLIENT_PUB)
CODES, ACCESS, REFRESH = {}, set(), set()
PREFS = {"rev": 3, "prefs": {"nodes.hidden": ["i19", "h:nowhere.example"]}} if __import__("os").environ.get("FAKE_OWNER", "") == "1" else {"rev": 0, "prefs": {}}
HANDOFF = {}  # key-handoff requests (docs/desktop-api.md addendum), 10-minute lifetime
NOW = int(time.time())
CENTRE = "http://127.0.0.1:%s" % PORT


def subscriptions(lang):
    zh = lang == "zh"
    return {"subscriptions": [
        {"id": "sco_0123456789abcdef0123456789abcdef", "node": {"instance_id": "i1", "node_no": 3, "country": "JP", "name": "东京" if zh else "Tokyo", "host": "nxtokyo.openwises.com"},
         "plan": {"name": "Claude Max", "seats": 1, "price_minor": 2000, "currency": "USD", "period": "month", "price_label": "$20.00 / month"},
         "status": "active", "status_label": "有效" if zh else "Active", "state": "ok", "delivered": True, "usable": True,
         "period_end": NOW + 20 * 86400, "renewal": {"auto_renew": True, "reason": "", "label": "自动续费" if zh else "Renews automatically"},
         "endpoint": "https://nxtokyo.openwises.com",
         "ai": [{"family": "claude", "name": "Claude", "usage": {"h5_pct": 40, "week_pct": 12}},
                {"family": "codex", "name": "Codex", "usage": {"h5_pct": 6, "week_pct": 3}}],
         "usage_updated": NOW - 300, "workspace": {"available": True},
         "links": {"subscriptions": CENTRE + "/account/subscriptions", "node": CENTRE + "/network/visit/api.tokyo.example"}},
        {"id": "sco_fedcba9876543210fedcba9876543210", "node": {"instance_id": "i2", "name": "新加坡" if zh else "Singapore", "host": "api.sg.example"},
         "plan": {"name": "Codex Pro", "seats": 1, "price_minor": 1500, "currency": "USD", "period": "month", "price_label": "$15.00 / month"},
         "status": "pending", "status_label": "待付款" if zh else "Awaiting payment", "state": "pending", "delivered": False, "usable": False,
         "period_end": 0, "renewal": {"auto_renew": False, "reason": "buyer", "label": ""}, "endpoint": "",
         "ai": [{"family": "codex", "name": "Codex", "usage": None}], "usage_updated": 0, "workspace": {"available": False},
         "links": {"subscriptions": CENTRE + "/account/subscriptions"}}]}


TWO = __import__("os").environ.get("FAKE_TWO_SEATS") in ("1", "same", "three")
# 0.3.30: FAKE_TWO_SEATS=same puts the second seat on the FIRST seat's node (one node, two seats).
SAME = __import__("os").environ.get("FAKE_TWO_SEATS") in ("same", "three")
# 0.3.41: FAKE_TWO_SEATS=three: three seats on one node, A at 100 % (5 h), B 30 %, C 10 %.
THREE = __import__("os").environ.get("FAKE_TWO_SEATS") == "three"
SEAT3 = "sco_3333333333333333333333333333333a"
SEAT2 = "sco_2222222222222222222222222222222a"


# 0.3.47: FAKE_SEAT2_SAME_WS=1: node 1.0.29 bind-mounts the account workspace on every seat's ~/workspace;
# both test seats are one test user, so the second seat reports the same ~/workspace.
def wpath(p):
    return WORKSPACE if __import__("os").environ.get("FAKE_SEAT2_SAME_WS", "") == "1" else p


def workspace(sub_id, lang):
    if TWO and sub_id in (SEAT2, SEAT3):
        return {"subscription_id": sub_id, "node": ({"instance_id": "i1", "name": "Tokyo", "host": "nxtokyo.openwises.com"} if SAME else {"instance_id": "i7", "name": "Hanoi", "host": "ows7777777777777777.openwises.com"}), "status": "ready", "status_label": "",
                "missing": [], "ssh": {"host": "127.0.0.1", "port": int(SSHD_PORT), "username": USER},
                "host_keys": [{"type": "ssh-ed25519", "sha256": HOST_FP}],
                "ssh_key": {"registered": True, "fingerprint": CLIENT_FP, "register_url": ""}, "workspace_path": wpath(WORKSPACE + "/seat2"), "updated": NOW}
    if sub_id != "sco_0123456789abcdef0123456789abcdef":
        return {"subscription_id": sub_id, "status": "unavailable", "status_label": "不可用" if lang == "zh" else "Unavailable", "missing": [], "ssh": {}, "host_keys": [], "ssh_key": {}}
    if COLD and not (COLD_STATE["at"] and time.time() - COLD_STATE["at"] > float(__import__("os").environ.get("COLD_REPORT_S", "60"))):
        return {"subscription_id": sub_id, "node": {"instance_id": "i1", "name": "Tokyo", "host": "api.tokyo.example"}, "status": "needs_ssh_key", "status_label": "",
                "missing": ["ssh_public_key_missing"], "ssh": {"host": "127.0.0.1", "port": int(SSHD_PORT), "username": USER},
                "host_keys": [{"type": "ssh-ed25519", "sha256": HOST_FP}], "key_state": "none",
                "ssh_key": {"registered": False, "fingerprint": "", "register_url": CENTRE + "/account/subscriptions/ssh-key?seat=" + sub_id},
                "workspace_path": WORKSPACE, "updated": NOW}
    if COLD:
        return {"subscription_id": sub_id, "node": {"instance_id": "i1", "name": "Tokyo", "host": "api.tokyo.example"}, "status": "ready", "status_label": "",
                "missing": [], "ssh": {"host": "127.0.0.1", "port": int(SSHD_PORT), "username": USER},
                "host_keys": [{"type": "ssh-ed25519", "sha256": HOST_FP}], "key_state": "installed",
                "ssh_key": {"registered": True, "fingerprint": COLD_STATE["fp"], "register_url": ""}, "workspace_path": WORKSPACE, "updated": NOW}
    if CHANNEL:
        return {"subscription_id": sub_id, "node": {"instance_id": "i1", "name": "Tokyo", "host": "api.tokyo.example"}, "status": "ready", "status_label": "",
                "missing": [], "ssh": {"host": "api.tokyo.example", "port": 22, "username": USER},
                "host_keys": [{"type": "ssh-ed25519", "sha256": HOST_FP}],
                "ssh_key": {"registered": True, "fingerprint": CLIENT_FP, "register_url": ""}, "workspace_path": WORKSPACE, "updated": NOW}
    return {"subscription_id": sub_id, "node": {"instance_id": "i1", "name": "Tokyo", "host": "api.tokyo.example"}, "status": "ready", "status_label": "",
            "missing": [], "ssh": {"host": "127.0.0.1", "port": int(SSHD_PORT), "username": USER},
            "host_keys": [{"type": "ssh-ed25519", "sha256": HOST_FP}],
            "ssh_key": {"registered": True, "fingerprint": CLIENT_FP, "register_url": CENTRE + "/account/subscriptions/ssh-key?seat=" + sub_id},
            "workspace_path": wpath(WORKSPACE), "updated": NOW}


def nodes(lang):
    zh = lang == "zh"
    return {"network_url": CENTRE + "/network/", "nodes": [
        {"host": "api.tokyo.example", "node_no": 3, "name": "东京" if zh else "Tokyo", "country": "JP", "country_name": "日本" if zh else "Japan", "city": "东京" if zh else "Tokyo",
         "description": "低延迟，适合东亚用户。" if zh else "Low latency for East Asia.", "online": True, "last_seen": NOW, "seats": {"total": 10, "used": 4}, "buyable": True, "likes": 12, "views": 340, "joined_at": NOW - 40 * 86400, "featured": True, "mine": True,
         "plans": [{"offer_id": 12, "name": "Claude Max", "ai_category": "Claude", "seats": 1, "price_minor": 2000, "currency": "USD", "period": "month", "price_label": "$20.00 / month", "buy_url": CENTRE + "/seat-checkout?instance=i1&offer=12"},
                   {"offer_id": 13, "name": "Codex Pro", "ai_category": "Codex", "seats": 1, "price_minor": 1500, "currency": "USD", "period": "month", "price_label": "$15.00 / month", "buy_url": CENTRE + "/seat-checkout?instance=i1&offer=13"}],
         "visit_url": CENTRE + "/network/visit/api.tokyo.example"},
        {"host": "api.fra.example", "node_no": 9, "name": "法兰克福" if zh else "Frankfurt", "country": "DE", "country_name": "德国" if zh else "Germany", "city": "法兰克福" if zh else "Frankfurt",
         "description": "", "online": True, "last_seen": NOW, "seats": {"total": 6, "used": 6}, "buyable": False, "likes": 4, "views": 88, "joined_at": NOW - 20 * 86400, "plans": [
            {"offer_id": 21, "name": "Claude Pro", "ai_category": "Claude", "seats": 1, "price_minor": 1000, "currency": "USD", "period": "month", "price_label": "$10.00 / month", "buy_url": ""}],
         "visit_url": CENTRE + "/network/visit/api.fra.example"},
        {"host": "api.sv.example", "node_no": 11, "name": "硅谷" if zh else "Silicon Valley", "country": "US", "country_name": "美国" if zh else "United States", "city": "",
         "description": "", "online": False, "last_seen": NOW - 3 * 86400, "seats": {"total": 4, "used": 1}, "buyable": False, "likes": 3, "views": 51, "joined_at": NOW - 26 * 86400, "plans": [], "visit_url": "", "node_path": "/n/11-sv"},
        {"host": "mac7.example", "node_no": 7, "name": "越南" if zh else "Vietnam", "country": "VN", "country_name": "越南" if zh else "Vietnam", "city": "",
         "description": "", "online": True, "last_seen": NOW, "seats": {"total": 4, "used": 4}, "buyable": False, "plans": [], "visit_url": CENTRE + "/network/visit/mac7.example"},
        {"host": "nowhere.example", "node_no": 12, "name": "节点" if zh else "Node", "country": "ZZ", "country_name": "", "city": "",
         "description": "", "online": False, "last_seen": 0, "never_online": True, "seats": {"total": 0, "used": 0}, "buyable": False, "likes": 0, "views": 5, "joined_at": NOW - 2 * 86400, "plans": [], "visit_url": ""}],
        "placeholders": [{"code": "P01", "city": "新加坡" if zh else "Singapore", "country": "SG", "country_name": "新加坡" if zh else "Singapore", "continent": "AS", "ai": "Claude · Codex"}],
        "notify_url": CENTRE + "/network/notify"}


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, code, body, headers=None):
        data = json.dumps(body).encode() if not isinstance(body, bytes) else body
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        q = dict(urllib.parse.parse_qsl(u.query))
        if u.path == "/oauth/authorize":
            assert q["client_id"] == "openwises-desktop-app" and q["code_challenge_method"] == "S256"
            assert q["redirect_uri"].startswith("http://127.0.0.1:") and q["redirect_uri"].endswith("/callback")
            code = secrets.token_urlsafe(16)
            CODES[code] = (q["code_challenge"], q["redirect_uri"])
            loc = q["redirect_uri"] + "?" + urllib.parse.urlencode({"code": code, "state": q["state"]})
            self.send_response(302)
            self.send_header("Location", loc)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if u.path == "/gw/v1/models":  # stand-in node gateway (OpenAI-compatible model list)
            if self.headers.get("Authorization") != "Bearer owk_test_workspace_key":
                return self.send(401, {"error": "unauthorized"})
            return self.send(200, {"object": "list", "data": [{"id": m} for m in ["claude-opus-4-5", "claude-sonnet-4-5", "glm-4.6", "qwen3-coder", "deepseek-r1", "gpt-5.1-codex", "codex/gpt-6.1-sol", "codex/gpt-6.1-terra"]]})
        if u.path.startswith("/api/desktop/v1/"):
            auth = self.headers.get("Authorization", "")
            if not auth.startswith("Bearer ") or auth[7:] not in ACCESS:
                return self.send(401, {"error": {"code": "invalid_token", "message": {"zh": "登录已失效，请重新登录。", "en": "Your sign-in has expired. Sign in again."}}})
            lang = q.get("lang", "zh")
            path = u.path[len("/api/desktop/v1/"):]
            if path == "me/prefs":  # 0.3.37: centre -64 prefs (in memory, ETag = revision)
                return self.send(200, {"version": 1, "prefs": PREFS["prefs"], "updated_at": PREFS["rev"]}, {"ETag": '"%d"' % PREFS["rev"]})
            if path == "me":
                return self.send(200, {"id": "acc_1", "email": "alice@example.com", "name": "Alice", "email_verified": True, "lang": lang,
                                       "scopes": ["subscriptions:read", "workspaces:read", "nodes:read"],
                                       "links": {"account": CENTRE + "/account", "subscriptions": CENTRE + "/account/subscriptions", "network": CENTRE + "/network/"}})
            if path == "subscriptions":
                if OWNER and not EMPTY:
                    subs = subscriptions(lang)
                    a = dict(subs["subscriptions"][0], display_name="Claude · 支付测试 A" if lang == "zh" else "Claude · Paid A", short_id="abcdef")
                    b = dict(a, id=SEAT2, display_name="Claude · 管理员分配" if lang == "zh" else "Claude · Assigned", short_id=SEAT2[-6:], manual=True)
                    subs["subscriptions"] = [a, b] + subs["subscriptions"][1:]
                    return self.send(200, subs)
                if TWO and not EMPTY:
                    subs = subscriptions(lang)
                    two = dict(subs["subscriptions"][0], id=SEAT2, node={"instance_id": "i7", "node_no": 7, "country": "VN", "name": "河内" if lang == "zh" else "Hanoi", "host": "ows7777777777777777.openwises.com"},
                               display_name="Claude · Max B" if lang != "zh" else "Claude · Max B", endpoint="https://ows7777777777777777.openwises.com", short_id=SEAT2[-6:])
                    if SAME:
                        two = dict(two, node=dict(subs["subscriptions"][0]["node"]), endpoint=subs["subscriptions"][0]["endpoint"])
                        subs["subscriptions"][0] = dict(subs["subscriptions"][0], display_name="Claude · Max A", short_id="abcdef")
                    extra = []
                    if THREE:
                        use = lambda h5: [{"family": "claude", "name": "Claude", "usage": {"h5_pct": h5, "week_pct": 12, "h5_reset": NOW + 7200, "week_reset": NOW + 3 * 86400}}]
                        subs["subscriptions"][0] = dict(subs["subscriptions"][0], display_name="Claude · 支付测试 A" if lang == "zh" else "Claude · Paid A", ai=use(100))
                        two = dict(two, display_name="Claude · 测试 B" if lang == "zh" else "Claude · Test B", ai=use(30))
                        extra = [dict(two, id=SEAT3, display_name="Claude · 席位 C" if lang == "zh" else "Claude · Seat C", short_id=SEAT3[-6:], ai=use(10) + [{"family": "codex", "name": "Codex", "usage": {"h5_pct": 0, "week_pct": 0}}])]
                        # 0.3.42 P0: FAKE_REVOKE_A=1: seat A ended by the admin (立即结束): revoked, no refund.
                        if __import__("os").environ.get("FAKE_REVOKE_A") == "1":
                            subs["subscriptions"][0] = dict(subs["subscriptions"][0], status="revoked", status_label="已退款" if lang == "zh" else "Refunded", state="off", usable=False,
                                                            lifecycle={"state": "revoked", "notice": "订阅已退款或撤销，服务已停止" if lang == "zh" else "This subscription was refunded or revoked; the service has stopped"})
                    # 0.3.42: FAKE_MANY=N adds seats on N-2 more nodes (switcher screenshots with 8 nodes).
                    cities = [("TH", "曼谷", "Bangkok"), ("SG", "新加坡", "Singapore"), ("JP", "大阪", "Osaka"), ("DE", "法兰克福", "Frankfurt"), ("US", "洛杉矶", "Los Angeles"), ("VN", "嘉林", "Gia Lam")]
                    for i in range(max(0, int(__import__("os").environ.get("FAKE_MANY", "0")) - 2)):
                        cc, zn, en = cities[i % len(cities)]
                        sid = "sco_%032x" % (0xabc000 + i)
                        extra.append(dict(subs["subscriptions"][0], id=sid, short_id=sid[-6:], display_name="Claude · Max %d" % (i + 3),
                                          node={"instance_id": "im%d" % i, "node_no": 20 + i, "country": cc, "name": zn if lang == "zh" else en, "name_zh": zn, "name_en": en, "host": "owsm%d.openwises.com" % i},
                                          period_end=NOW + (3 + i) * 86400,
                                          ai=[{"family": "claude", "name": "Claude", "usage": {"h5_pct": 10 * i, "week_pct": 5 * i, "h5_reset": NOW + 3600, "week_reset": NOW + 2 * 86400}}]))
                    subs["subscriptions"] = [subs["subscriptions"][0], two] + extra + subs["subscriptions"][1:]
                    return self.send(200, subs)
                return self.send(200, {"subscriptions": []} if EMPTY else subscriptions(lang))
            if path.startswith("subscriptions/") and path.endswith("/workspace"):
                return self.send(200, workspace(path.split("/")[1], lang))
            if path == "nodes":
                return self.send(200, nodes(lang))
            # 0.3.27 sharer steps (centre -15c2), only with FAKE_SHARER=deployed|upstream|selling.
            if SHARER and path == "sharer/seats/pending":
                return self.send(200, {"seats": PENDING})
            if SHARER and path == "sharer":
                return self.send(200, sharer())
            if SHARER and path == "sharer/cities":
                return self.send(200, {"cities": [{"id": "vn-hanoi", "country": "VN", "continent": "AS", "name_zh": "河内", "name_en": "Hanoi"},
                                                  {"id": "jp-tokyo", "country": "JP", "continent": "AS", "name_zh": "东京", "name_en": "Tokyo"},
                                                  {"id": "sg-singapore", "country": "SG", "continent": "AS", "name_zh": "新加坡", "name_en": "Singapore"}]})
            if SHARER and path == "nodes/i9/plans/suggest":
                return self.send(200, {"capacity": {"seats": 4, "allowed": 3, "rule": "4/Max", "override": None}, "warn_pct": 30, "suggestions": [
                    {"name": "Claude Max A", "family": "claude", "seats": 1, "period": "month", "price_minor": 2900, "currency": "USD", "median_minor": 3200, "median_sample": 14, "limits": {"h5_usd": None, "week_usd": None}, "max_seats_total": 4}]})
            if SHARER and path == "nodes/i9/plans":
                return self.send(200, {"plans": SHARER_STATE["plans"], "rev": SHARER_STATE["rev"]})
            if SHARER and path.startswith("nodes/i9/upstream/") and path.endswith("/status"):
                return self.send(200, {"state": "signed_in", "provider": "claude", "plan": "max", "accounts": 1})
            if path == "key-handoff":
                now = int(time.time())
                return self.send(200, {"requests": [dict(id=k, device=v["device"], public_key=v["public_key"], created=v["created"], expires_at=v["expires_at"])
                                                    for k, v in HANDOFF.items() if v["status"] == "pending" and v["expires_at"] > now and v["token"] != auth[7:]]})
            if path.startswith("key-handoff/") and path[12:] in HANDOFF:
                v = HANDOFF[path[12:]]
                return self.send(200, {"id": path[12:], "status": v["status"], "expires_at": v["expires_at"], "envelope": v.get("envelope")})
            return self.send(404, {"error": {"code": "not_found", "message": {"zh": "找不到", "en": "Not found"}}})
        self.send(200, b"<html><body>test centre page</body></html>", {"Content-Type": "text/html"})

    def do_PUT(self):
        n = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(n).decode()
        auth = self.headers.get("Authorization", "")
        if not auth.startswith("Bearer ") or auth[7:] not in ACCESS:
            return self.send(401, {"error": {"code": "invalid_token", "message": {"zh": "", "en": ""}}})
        if self.path.split("?")[0] != "/api/desktop/v1/me/prefs":
            return self.send(404, {})
        im = self.headers.get("If-Match")
        if im is None:
            return self.send(428, {"error": {"code": "prefs_precondition_required"}})
        cur = '"%d"' % PREFS["rev"]
        if im not in (cur, "*"):
            return self.send(412, {"error": {"code": "prefs_conflict"}, "current": {"version": 1, "prefs": PREFS["prefs"], "updated_at": PREFS["rev"]}}, {"ETag": cur})
        PREFS["prefs"] = json.loads(raw or "{}").get("prefs", {})
        PREFS["rev"] += 1
        print("prefs put rev=%d" % PREFS["rev"], flush=True)
        return self.send(200, {"version": 1, "prefs": PREFS["prefs"], "updated_at": PREFS["rev"]}, {"ETag": '"%d"' % PREFS["rev"]})

    def do_DELETE(self):
        rid = self.path[len("/api/desktop/v1/key-handoff/"):]
        HANDOFF.pop(rid, None)
        self.send(200, {})

    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(n).decode()
        if self.path.startswith("/api/desktop/v1/subscriptions/") and self.path.split("?")[0].endswith("/workspace"):
            # 0.3.51 e2e: the node 1.0.30 hygiene trash (ws-trash / ws-restore), kept in FAKE_HYG_TRASH:
            # <id>/f + <id>/meta.json {"path": <workspace-relative>, "size", "deleted_at", "expires_at"}.
            import os, shutil, pwd
            body = json.loads(raw or "{}"); action = body.get("action", ""); args = body.get("args") or {}
            root = os.environ.get("FAKE_HYG_TRASH", "")
            result = {"state": "ok"}
            if action == "ws-trash":
                ents = []
                for i in sorted(os.listdir(root)) if root and os.path.isdir(root) else []:
                    try: m = json.load(open(os.path.join(root, i, "meta.json")))
                    except Exception: continue
                    ents.append({"id": i, "path": m["path"], "size": m.get("size", 0), "deleted_at": m.get("deleted_at", 0), "expires_at": m.get("expires_at", 0)})
                result = {"state": "ok", "trash": ents}
            elif action == "ws-restore":
                i = str(args.get("trash_id", ""))
                if not root or not re.fullmatch(r"[A-Za-z0-9_-]+", i) or not os.path.isdir(os.path.join(root, i)):
                    self.send(200, {"ok": False, "error": "not_found"}); return
                m = json.load(open(os.path.join(root, i, "meta.json")))
                dst = os.path.join(WORKSPACE, m["path"]); u = pwd.getpwnam(USER)
                # Like the node (MkdirAll, then Heal): new parents belong to the account.
                d, made = os.path.dirname(dst), []
                while not os.path.isdir(d): made.append(d); d = os.path.dirname(d)
                for d in reversed(made): os.mkdir(d, 0o700); os.chown(d, u.pw_uid, u.pw_gid)
                while os.path.lexists(dst): dst += ".restored"
                shutil.move(os.path.join(root, i, "f"), dst); shutil.rmtree(os.path.join(root, i))
                os.chown(dst, u.pw_uid, u.pw_gid)
                result = {"state": "ok", "restored": os.path.relpath(dst, WORKSPACE)}
            print("hygiene " + action, flush=True)
            self.send(200, {"ok": True, "result": result}); return
        if self.path.startswith("/api/desktop/v1/clients/ping"):
            # 0.3.43 installed-clients telemetry: body keys logged (install_id only with diagnostics on).
            print("clients-ping " + json.dumps(sorted(json.loads(raw or "{}").keys())), flush=True)
            self.send_response(204); self.end_headers(); return
        if self.path.startswith("/api/desktop/v1/web-handoff"):
            # 0.3.32 e2e: the body (target, lang) is logged; the page URL itself is never opened here.
            print("web-handoff body " + json.dumps(json.loads(raw or "{}"), sort_keys=True), flush=True)
            return self.send(200, {"url": CENTRE + "/account/desktop/web?code=e2e"})
        if self.path.startswith("/api/desktop/v1/key-handoff"):
            auth = self.headers.get("Authorization", "")
            if not auth.startswith("Bearer ") or auth[7:] not in ACCESS:
                return self.send(401, {"error": {"code": "invalid_token", "message": {"zh": "", "en": ""}}})
            body = json.loads(raw or "{}")
            rest = self.path[len("/api/desktop/v1/key-handoff"):]
            if rest == "":
                rid = "kh_" + secrets.token_hex(16)
                HANDOFF[rid] = {"device": body.get("device", ""), "public_key": body["public_key"], "created": int(time.time()), "expires_at": int(time.time()) + 600, "status": "pending", "token": auth[7:]}
                return self.send(201, {"id": rid, "expires_at": HANDOFF[rid]["expires_at"]})
            rid, _, act = rest.lstrip("/").partition("/")
            if rid in HANDOFF and act == "approve":
                HANDOFF[rid].update(status="approved", envelope=body)
                return self.send(200, {})
            if rid in HANDOFF and act == "deny":
                HANDOFF[rid]["status"] = "denied"
                return self.send(200, {})
            return self.send(404, {"error": {"code": "not_found", "message": {"zh": "", "en": ""}}})
        # 0.3.45 (centre 88): 分配席位 → 「新建份额」, pending list, cancel (the contract of docs/desktop-api.md §3.7a).
        if SHARER and self.path.split("?")[0] == "/api/desktop/v1/sharer/nodes/i9/seats":
            body = json.loads(raw or "{}")
            print("assign body " + json.dumps(body, sort_keys=True, ensure_ascii=False), flush=True)
            if body.get("email") == "nobody@example.com":
                return self.send(422, {"error": "no_account", "field": "email", "message": "No account uses this e-mail. Ask them to sign up first.", "errors": []})
            bad = [k for k in (body.get("limits") or {}) if k not in ("claude_5h", "claude_week", "codex_5h", "codex_week")]
            if bad:
                return self.send(422, {"error": "invalid_limit", "field": "limits", "message": "Unknown allowance.", "errors": []})
            ref = "ms_" + secrets.token_hex(6)
            name = body.get("share_name") or "手动份额 1"
            PENDING.append({"seat_ref": ref, "instance_id": "i9", "plan_name": name, "email": body["email"], "note": "", "state": "waiting", "reason_code": None, "reason": None, "start": "2026-12-06", "end": "2027-01-06", "created": int(time.time())})
            PENDING.append({"seat_ref": "ms_failed", "instance_id": "i9", "plan_name": "手动份额 0", "email": "old@example.com", "note": "", "state": "failed", "reason_code": "offer_timeout", "reason": "The node never published this share (is it offline?). Check the node and assign again.", "start": "2026-12-01", "end": "2027-01-01", "created": int(time.time())}) if not any(p["seat_ref"] == "ms_failed" for p in PENDING) else None
            return self.send(200, {"seat_ref": ref, "status": "pending", "instance_id": "i9", "plan_name": name, "start": "2026-12-06", "end": "2027-01-06"})
        m = re.match(r"^/api/desktop/v1/sharer/seats/([A-Za-z0-9_-]+)/pending-cancel$", self.path.split("?")[0])
        if SHARER and m:
            if not any(p["seat_ref"] == m.group(1) for p in PENDING):
                return self.send(404, {"error": {"code": "not_found", "message": {"zh": "", "en": ""}}})
            PENDING[:] = [p for p in PENDING if p["seat_ref"] != m.group(1)]
            return self.send(200, {"seat_ref": m.group(1), "status": "cancelled"})
        m = re.match(r"^/api/desktop/v1/sharer/seats/([A-Za-z0-9_-]+)/hide$", self.path.split("?")[0])
        if SHARER and m:
            return self.send(200, {"seat_ref": m.group(1), "instance_id": "i9", "status": "hidden"})
        if SHARER and self.path.split("?")[0] == "/api/desktop/v1/sharer/nodes/i9/seats/clean-ended":
            return self.send(200, {"instance_id": "i9", "hidden": 1})
        m = re.match(r"^/api/desktop/v1/sharer/nodes/i9/plans/([A-Za-z0-9_-]+)/delete$", self.path.split("?")[0])
        if SHARER and m:
            body = json.loads(raw or "{}")
            ref = m.group(1)
            pl = next((p for p in SHARER_STATE["plans"] if p.get("ref") == ref), None)
            if not pl:
                return self.send(404, {"error": {"code": "not_found", "message": {"zh": "", "en": ""}}})
            if pl.get("sold", 0) > 0 and not body.get("end_seats"):
                return self.send(422, {"error": "plan_in_use", "field": "ref", "message": "Seats are still using this plan."})
            SHARER_STATE["plans"] = [p for p in SHARER_STATE["plans"] if p.get("ref") != ref]
            return self.send(200, {"instance_id": "i9", "ref": ref, "status": "deleted", "ended_seats": int(pl.get("sold", 0)) if body.get("end_seats") else 0})
        if SHARER and self.path.startswith("/api/desktop/v1/nodes/i9/"):
            sub = self.path.split("?")[0][len("/api/desktop/v1/nodes/i9/"):]
            body = json.loads(raw or "{}")
            if sub == "location":
                c = {"vn-hanoi": ("VN", "河内", "Hanoi"), "jp-tokyo": ("JP", "东京", "Tokyo"), "sg-singapore": ("SG", "新加坡", "Singapore")}.get(body.get("city_id"))
                if not c:
                    return self.send(422, {"error": "unknown_city", "field": "city_id", "message": "Choose a city from the list."})
                SHARER_STATE["location"] = {"city_id": body["city_id"], "country": c[0], "continent": "AS", "name_zh": c[1], "name_en": c[2]}
                return self.send(200, {"location": SHARER_STATE["location"], "label": "%s %s #9" % (c[0], c[2])})
            if sub == "plans":
                if body.get("rev") != SHARER_STATE["rev"]:
                    return self.send(409, {"error": {"code": "conflict", "message": {"zh": "", "en": ""}}})
                keep = [p for p in SHARER_STATE["plans"] if p.get("assign_only") and p["name"].lower() not in {str(q.get("name", "")).lower() for q in body.get("plans", [])}]
                SHARER_STATE["plans"] = keep + [dict(p, ref="p%d" % i, sold=0, enabled=False, assign_only=False) for i, p in enumerate(body.get("plans", []))]
                SHARER_STATE["rev"] += 1
                return self.send(200, {"ok": True, "rev": SHARER_STATE["rev"], "plans": SHARER_STATE["plans"], "warnings": []})
            if sub == "plans/publish":
                refs = body.get("refs") or [p["ref"] for p in SHARER_STATE["plans"]]
                if any(p.get("assign_only") and p["ref"] in refs for p in SHARER_STATE["plans"]):
                    return self.send(422, {"error": "price_for_sale", "field": "price_minor", "message": "A plan without a price cannot go on sale."})
                for p in SHARER_STATE["plans"]:
                    if p["ref"] in refs: p["enabled"] = True
                SHARER_STATE["on_sale"] = sum(1 for p in SHARER_STATE["plans"] if p.get("enabled"))
                return self.send(200, {"ok": True, "on_sale": SHARER_STATE["on_sale"]})
            if sub.startswith("upstream/") and sub.endswith("/start"):
                return self.send(200, {"session": "s1", "state": "pending", "open_url": None})
            return self.send(404, {"error": {"code": "not_found", "message": {"zh": "", "en": ""}}})
        if CHANNEL and self.path.startswith("/api/desktop/v1/subscriptions/") and self.path.split("?")[0].endswith("/channel"):
            auth = self.headers.get("Authorization", "")
            if not auth.startswith("Bearer ") or auth[7:] not in ACCESS:
                return self.send(401, {"error": {"code": "invalid_token", "message": {"zh": "", "en": ""}}})
            print("channel link", flush=True)
            return self.send(200, {"url": "%s?ticket=%s&exp=%d" % (CHANNEL, secrets.token_hex(8), int(time.time()) + 120)})
        if COLD and self.path.startswith("/api/desktop/v1/subscriptions/") and self.path.split("?")[0].endswith("/ssh-key"):
            auth = self.headers.get("Authorization", "")
            if not auth.startswith("Bearer ") or auth[7:] not in ACCESS:
                return self.send(401, {"error": {"code": "invalid_token", "message": {"zh": "", "en": ""}}})
            key = json.loads(raw or "{}").get("public_key", "").strip()
            kfp = "SHA256:" + base64.b64encode(hashlib.sha256(base64.b64decode(key.split()[1])).digest()).decode().rstrip("=")
            if COLD_STATE["pending"] > 0:
                COLD_STATE["pending"] -= 1
                return self.send(502, {"error": {"code": "node_refused", "message": {"zh": "节点暂时没有接受这把公钥，请稍后再试。", "en": "The node did not accept the key right now."}},
                                       "ssh_ready": False, "fingerprint": kfp, "key_state": "pending"})
            def install(k=key):  # COLD_AUTH_DELAY: the key works only a few seconds after the 200
                with open(__import__("os").environ["COLD_AUTH_KEYS"], "a") as f:
                    f.write(k + "\n")
            lag = float(__import__("os").environ.get("COLD_AUTH_DELAY", "0"))
            __import__("threading").Timer(lag, install).start() if lag else install()
            COLD_STATE.update(fp=kfp, at=time.time())
            return self.send(200, {"ok": True, "ssh_ready": True, "fingerprint": kfp, "key_state": "installed"})
        form = dict(urllib.parse.parse_qsl(raw))
        if self.path == "/oauth/token":
            if form.get("grant_type") == "authorization_code":
                entry = CODES.pop(form.get("code", ""), None)
                verifier = form.get("code_verifier", "")
                challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
                if not entry or entry[0] != challenge or entry[1] != form.get("redirect_uri"):
                    return self.send(400, {"error": "invalid_grant", "message": {"zh": "登录已失效，请重新登录。", "en": "Your sign-in has expired. Sign in again."}})
            elif form.get("grant_type") == "refresh_token":
                if form.get("refresh_token") not in REFRESH:
                    return self.send(400, {"error": "invalid_grant", "message": {"zh": "登录已失效，请重新登录。", "en": "Your sign-in has expired. Sign in again."}})
                REFRESH.discard(form["refresh_token"])
            else:
                return self.send(400, {"error": "unsupported_grant_type"})
            a, r = "owda_" + secrets.token_hex(8), "owdr_" + secrets.token_hex(8)
            ACCESS.add(a)
            REFRESH.add(r)
            return self.send(200, {"access_token": a, "token_type": "Bearer", "expires_in": 3600, "refresh_token": r, "refresh_token_expires_in": 2592000,
                                   "scope": "subscriptions:read workspaces:read nodes:read"})
        if self.path == "/oauth/revoke":
            REFRESH.discard(form.get("token"))
            return self.send(200, {})
        self.send(404, {})


SERVER = ThreadingHTTPServer(("127.0.0.1", int(PORT)), H)
# 0.3.35: FAKE_OFFLINE_AFTER=n -> the centre stops answering n s after start (connections refused).
if __import__("os").environ.get("FAKE_OFFLINE_AFTER"):
    import threading

    def _off():
        time.sleep(float(__import__("os").environ["FAKE_OFFLINE_AFTER"]))
        print("going offline", flush=True)
        SERVER.shutdown()
        SERVER.server_close()
    threading.Thread(target=_off, daemon=True).start()
SERVER.serve_forever()
