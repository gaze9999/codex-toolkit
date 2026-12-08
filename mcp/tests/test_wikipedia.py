"""Opt-in stdio smoke test using Wikimedia's live public endpoints."""
import asyncio
import os
from pathlib import Path
import unittest


@unittest.skipUnless(os.environ.get("WIKIPEDIA_LIVE_TEST") == "1", "requires live Wikimedia access")
class WikipediaLiveTest(unittest.TestCase):
    def test_lookup(self):
        asyncio.run(self.lookup())

    async def lookup(self):
        from mcp import ClientSession, StdioServerParameters
        from mcp.client.stdio import stdio_client

        crate = Path(__file__).resolve().parents[1] / "mcp_servers/wikipedia"
        executable = "wikipedia-mcp.exe" if os.name == "nt" else "wikipedia-mcp"
        path = Path(os.environ.get("WIKIPEDIA_MCP_BIN", crate / "target/release" / executable))
        params = StdioServerParameters(command=str(path.resolve()))
        async with stdio_client(params) as streams, ClientSession(*streams) as session:
            server = await session.initialize()
            self.assertEqual(server.server_info.name, "Wikipedia")
            self.assertIn("answer_language", server.instructions)

            async def call(name, **args):
                result = await session.call_tool(name, args)
                self.assertFalse(result.is_error, result.content)
                return result.structured_content

            tools = {tool.name: tool for tool in (await session.list_tools()).tools}
            self.assertEqual(set(tools), {
                "wikipedia_languages", "wikipedia_discover", "wikipedia_search", "wikipedia_read",
            })
            self.assertTrue(all(tool.annotations.read_only_hint for tool in tools.values()))
            self.assertTrue(all(tool.output_schema["type"] == "object" for tool in tools.values()))
            languages = await call("wikipedia_languages")
            self.assertIn("nan", languages)
            self.assertIn("cy", languages)
            topic = await call("wikipedia_discover", query="Q142243678", query_language="en")
            title = topic["topics"][0]["articles"]["cy"]
            hits = await call("wikipedia_search", query=title, source_language="cy")
            self.assertIn(title, [entry["title"] for entry in hits["articles"]])
            page = await call("wikipedia_read", title=title, source_language="cy", answer_language="zh-TW")
            self.assertTrue(page["text"].strip())
            self.assertTrue(page["url"].startswith("https://cy.wikipedia.org/"))
            self.assertEqual(page["answer_language"], "zh-TW")
            continuation = await call(
                "wikipedia_read", title=title, source_language="cy", answer_language="zh-TW", offset=1,
            )
            self.assertEqual(continuation["text"], page["text"][1:])
            self.assertEqual(continuation["revision"], page["revision"])
            print(topic["topics"][0]["articles"], page["url"])
            topic = await call("wikipedia_discover", query="Taipei", query_language="en")
            self.assertTrue(any("zh" in item["articles"] for item in topic["topics"]))
            invalid = await session.call_tool("wikipedia_search", {"query": title, "source_language": "invalid"})
            self.assertTrue(invalid.is_error)


if __name__ == "__main__":
    unittest.main()
