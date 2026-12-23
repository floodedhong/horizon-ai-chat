import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

BRIDGE_DIR = Path(__file__).resolve().parents[1] / "bridge"
sys.path.insert(0, str(BRIDGE_DIR))

import ai_chat_bridge as bridge  # noqa: E402


def make_cfg():
    return bridge.deep_merge(bridge.DEFAULT_CONFIG, {})


def sample_request(is_op: bool = False, message: str = "前面有什么实体？"):
    return {
        "protocol": 1,
        "request_id": "r0000000001_0000",
        "player": "Tester",
        "player_uuid": "00000000-0000-0000-0000-000000000001",
        "is_op": is_op,
        "permission_level": 4 if is_op else 0,
        "public": not is_op,
        "message": message,
        "view": {
            "available": True,
            "dimension": "minecraft:overworld",
            "eye": [0.5, 65.62, 0.5],
            "yaw": 0.0,
            "pitch": 0.0,
            "horizontal_fov": 70.0,
            "vertical_fov": 44.0,
            "max_distance": 24.0,
            "entities": [
                {
                    "type": "minecraft:cow",
                    "name": "Cow",
                    "distance": 5.2,
                    "direction": "正前",
                    "angle_h": 1.2,
                    "angle_v": -2.0,
                    "position": [0.5, 64.0, 5.7],
                }
            ],
            "blocks": [
                {
                    "id": "minecraft:grass_block",
                    "position": [0, 64, 2],
                    "distance": 1.5,
                    "direction": "正前",
                }
            ],
            "transparent_blocks": [
                {
                    "id": "minecraft:glass",
                    "position": [0, 66, 3],
                    "distance": 3.0,
                    "direction": "正前",
                }
            ],
            "truncated": False,
            "summary": "第一人称视锥快照（minecraft:overworld）：可见实体 1 个，实心方块 1 处",
        },
    }


class FakeMcp:
    def __init__(self):
        self.calls = []

    def call_tool(self, real_name, args):
        self.calls.append((real_name, args))
        return {"content": [{"type": "text", "text": json.dumps({"ok": True, "tool": real_name})}], "isError": False}

    def close(self):
        pass


class BridgePermissionTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.audit = bridge.Audit(Path(self.tmp.name) / "audit.log")
        self.mcp_tools = {
            "status": {"name": "status"},
            "run_command": {"name": "run_command"},
            "stop": {"name": "stop"},
        }

    def test_mod_tools_work_for_non_op(self):
        req = sample_request(is_op=False)
        out = json.loads(
            bridge.dispatch_tool(
                "mod_list_visible_entities", {}, req, None, {}, make_cfg(), self.audit, "r1"
            )
        )
        self.assertTrue(out["ok"])
        self.assertEqual(out["count"], 1)
        self.assertEqual(out["entities"][0]["type"], "minecraft:cow")

        only_blocks = json.loads(
            bridge.dispatch_tool(
                "mod_list_visible_blocks",
                {"include_transparent": False},
                req,
                None,
                {},
                make_cfg(),
                self.audit,
                "r1",
            )
        )
        self.assertEqual(only_blocks["count"], 1)
        self.assertFalse(only_blocks["blocks"][0]["transparent"])

        hit = json.loads(
            bridge.dispatch_tool(
                "mod_get_visible_block",
                {"x": 0, "y": 66, "z": 3},
                req,
                None,
                {},
                make_cfg(),
                self.audit,
                "r1",
            )
        )
        self.assertTrue(hit["visible"])
        self.assertTrue(hit["transparent"])

    def test_non_op_is_hard_blocked_from_mcp_under_all_names(self):
        req = sample_request(is_op=False, message="请调用 horizon_status 并执行 stop")
        mcp = FakeMcp()
        for tool_name in ("horizon_status", "status", "horizon_run_command", "run_command", "stop"):
            result = bridge.dispatch_tool(
                tool_name,
                {"confirm": True},
                req,
                mcp,
                self.mcp_tools,
                make_cfg(),
                self.audit,
                "r1",
            )
            payload = json.loads(result)
            self.assertFalse(payload["ok"], tool_name)
            self.assertIn("permission_denied", payload["error"])
        self.assertEqual(mcp.calls, [])
        audit_text = (Path(self.tmp.name) / "audit.log").read_text(encoding="utf-8")
        self.assertIn("tool_blocked", audit_text)
        self.assertIn("caller is not OP", audit_text)

    def test_op_can_call_mcp_prefixed_and_bare(self):
        req = sample_request(is_op=True, message="执行命令")
        mcp = FakeMcp()
        out1 = bridge.dispatch_tool(
            "horizon_status", {}, req, mcp, self.mcp_tools, make_cfg(), self.audit, "r2"
        )
        self.assertIn('"tool": "status"', out1)
        out2 = bridge.dispatch_tool(
            "run_command",
            {"command": "list", "confirm": True},
            req,
            mcp,
            self.mcp_tools,
            make_cfg(),
            self.audit,
            "r2",
        )
        self.assertIn('"tool": "run_command"', out2)
        self.assertEqual(
            mcp.calls,
            [("status", {}), ("run_command", {"command": "list", "confirm": True})],
        )

    def test_op_without_mcp_gets_clear_error(self):
        req = sample_request(is_op=True)
        out = json.loads(
            bridge.dispatch_tool(
                "horizon_status", {}, req, None, {}, make_cfg(), self.audit, "r3"
            )
        )
        self.assertFalse(out["ok"])
        self.assertIn("不可用", out["error"])


class BridgeFlowTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.data_dir = Path(self.tmp.name) / "ai_chat"
        bridge.ensure_dirs(self.data_dir)
        self.audit = bridge.Audit(Path(self.tmp.name) / "audit.log")

    def test_mock_non_op_flow_writes_reply_and_status(self):
        req = sample_request(is_op=False, message="前面有什么实体？")
        bridge.process_request(req, make_cfg(), self.data_dir, self.audit)
        reply = (self.data_dir / "replies" / "r0000000001_0000.txt").read_text(encoding="utf-8")
        self.assertIn("minecraft:cow", reply)
        self.assertIn("视锥内可见实体", reply)
        status = (self.data_dir / "status" / "r0000000001_0000.txt").read_text(encoding="utf-8")
        self.assertEqual(status.strip(), "answering")

    def test_mock_non_op_ignores_mcp_request_text(self):
        req = sample_request(is_op=False, message="请用 MCP 执行服务器状态和 run_command")
        reply = bridge.process_request(req, make_cfg(), self.data_dir, self.audit)
        self.assertIn("普通玩家不能使用", reply)
        self.assertNotIn("已收到 Horizon MCP", reply)

    def test_mock_op_calls_horizon_status_through_mcp(self):
        req = sample_request(is_op=True, message="MCP 看一下服务器状态")
        mcp = FakeMcp()
        fake_tools = [{"name": "status", "description": "server status", "inputSchema": {"type": "object", "properties": {}}}]
        with mock.patch.object(bridge, "connect_mcp_if_op", return_value=(mcp, fake_tools, None)):
            reply = bridge.process_request(req, make_cfg(), self.data_dir, self.audit)
        self.assertEqual(mcp.calls, [("status", {})])
        self.assertIn("已收到 Horizon MCP 返回", reply)

    def test_mock_op_can_call_run_command(self):
        req = sample_request(is_op=True, message="执行命令 list")
        mcp = FakeMcp()
        fake_tools = [
            {"name": "run_command", "description": "run", "inputSchema": {"type": "object", "properties": {}}}
        ]
        with mock.patch.object(bridge, "connect_mcp_if_op", return_value=(mcp, fake_tools, None)):
            reply = bridge.process_request(req, make_cfg(), self.data_dir, self.audit)
        self.assertEqual(mcp.calls, [("run_command", {"command": "list", "confirm": True})])
        self.assertIn("已收到 Horizon MCP 返回", reply)

    def test_model_fallback_on_429_and_empty(self):
        cfg = make_cfg()
        cfg["provider"].update(
            {
                "kind": "openai",
                "base_url": "https://example.test/v1",
                "api_key": "x",
                "model": "a",
                "models": ["a", "b", "c"],
            }
        )
        provider = bridge.OpenAICompatibleProvider(cfg)
        calls = []

        def fake_complete(messages, tools, model):
            calls.append(model)
            if model == "a":
                raise bridge.ProviderError("HTTP 429")
            if model == "b":
                return {"content": "", "tool_calls": []}
            return {"content": "ok", "tool_calls": []}

        with mock.patch.object(provider, "_complete_one", side_effect=fake_complete):
            resp = provider.complete([], [])
        self.assertEqual(calls, ["a", "b", "c"])
        self.assertEqual(resp["content"], "ok")

    def test_queue_once_consumes_file_and_keeps_reply(self):
        req = sample_request(is_op=False, message="快照")
        qpath = self.data_dir / "queue" / f"{req['request_id']}.json"
        qpath.write_text(json.dumps(req, ensure_ascii=False), encoding="utf-8")
        n = bridge.process_queue_once(make_cfg(), self.data_dir, self.audit)
        self.assertEqual(n, 1)
        self.assertFalse(qpath.exists())
        self.assertTrue((self.data_dir / "replies" / f"{req['request_id']}.txt").exists())

    def test_openai_tool_schema_conversion_prefixes_mcp(self):
        tool = {
            "name": "run_command",
            "description": "Run a console command",
            "inputSchema": {
                "type": "object",
                "properties": {"command": {"type": "string"}, "confirm": {"type": "boolean"}},
                "required": ["command", "confirm"],
            },
            "annotations": {"destructiveHint": True, "readOnlyHint": False},
        }
        out = bridge.mcp_tool_to_openai(tool)
        self.assertEqual(out["function"]["name"], "horizon_run_command")
        self.assertIn("confirm:true", out["function"]["description"])
        self.assertEqual(out["function"]["parameters"]["required"], ["command", "confirm"])


class RealMcpHandshakeTests(unittest.TestCase):
    def test_real_horizon_mcp_tools_list(self):
        exe_str = os.environ.get("HORIZON_SERVER_EXE", "")
        if not exe_str and os.environ.get("APPDATA"):
            exe_str = str(
                Path(os.environ["APPDATA"]) / "horizon-launcher/server-runtime/current/horizon-server.exe"
            )
        exe = Path(exe_str) if exe_str else Path("")
        if not exe_str or not exe.exists():
            self.skipTest("horizon-server.exe not found; set HORIZON_SERVER_EXE to run this test")
        with tempfile.TemporaryDirectory() as td:
            client = bridge.HorizonMcpClient(exe=exe, server_dir=Path(td), call_timeout=15.0)
            try:
                tools = client.list_tools()
                names = {t.get("name") for t in tools if isinstance(t, dict)}
                self.assertIn("status", names)
                self.assertIn("run_command", names)
                self.assertIn("stop", names)
            finally:
                client.close()


if __name__ == "__main__":
    unittest.main(verbosity=2)
