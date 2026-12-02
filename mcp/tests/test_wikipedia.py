"""Opt-in stdio smoke test using Wikimedia's live public endpoints."""
import asyncio
import os
from pathlib import Path
import sys
import unittest


@unittest.skipUnless(os.environ.get("WIKIPEDIA_LIVE_TEST") == "1", "requires live Wikimedia access")
class WikipediaLiveTest(unittest.TestCase):
    def test_lookup(self):
        asyncio.run(self.lookup())

    async def lookup(self):
        from mcp import ClientSession, StdioServerParameters
        from mcp.client.stdio import stdio_client

        server = Path(__file__).resolve().parents[1] / "mcp_servers/wikipedia/server.py"
        params = StdioServerParameters(command=sys.executable, args=[str(server)])
        async with stdio_client(params) as streams, ClientSession(*streams) as session:
            await session.initialize()

            async def call(name, **args):
                result = await session.call_tool(name, args)
                self.assertFalse(result.is_error, result.content)
                return result.structured_content

            self.assertEqual(len((await session.list_tools()).tools), 4)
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
            print(topic["topics"][0]["articles"], page["url"], page["text"][:350])
            topic = await call("wikipedia_discover", query="Taipei", query_language="en")
            self.assertTrue(any("zh" in item["articles"] for item in topic["topics"]))
            invalid = await session.call_tool("wikipedia_search", {"query": title, "source_language": "invalid"})
            self.assertTrue(invalid.is_error)


if __name__ == "__main__":
    unittest.main()
