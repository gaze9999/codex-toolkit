# 維基百科跨語言查詢 MCP

這個唯讀 MCP 連到 Wikimedia 官方 API, 由用戶端依使用者指定的語言整理答案並引用原文, 查詢公開條目不需要 API 金鑰

## 啟動

在 Toolkit 根目錄用 Rust 1.89 以上版本建置

```sh
cargo build --locked --release --manifest-path mcp/mcp_servers/wikipedia/Cargo.toml
```

在 MCP 用戶端新增 stdio 服務, 將 `command` 設為下方執行檔的絕對路徑, `args` 留空

```text
mcp/mcp_servers/wikipedia/target/release/wikipedia-mcp
```

Windows 的執行檔名稱是 `wikipedia-mcp.exe`, 如已使用 Python 版, 更新原有服務的啟動命令即可, Rust 執行檔啟動時不需要 Python 或 Rust 工具鏈

## 查詢方式

可以要求"查威爾斯語維基百科的 Y Tad Afradlon, 用台灣繁體中文介紹, 附上原文", 也可以提供 Wikidata 編號請用戶端找出有哪些語言的條目

| 工具 | 用途 |
|---|---|
| `wikipedia_languages` | 從 SiteMatrix 取得開放的維基百科語言版本與語言代碼 |
| `wikipedia_discover` | 用名稱與查詢語言, 或 Wikidata QID, 找出候選主題及其已連結的維基百科條目 |
| `wikipedia_search` | 指定語言版本及關鍵字, 直接搜尋標題與內文, 適合查地方名稱及尚未連到 Wikidata 的條目 |
| `wikipedia_read` | 用原文標題與語言版本取回內文, 原文網址與修訂編號, 長文可用 next_offset 接續讀取 |

只有單一語言版本時, 用戶端直接根據該版本回答, 可把回答語言指定為台灣繁體中文或其他語言, 原文專名或語意不確定的詞保留原文供核對

Wikidata 依已收錄的名稱與別名比對, 只知道中文名稱且找不到時, 可改用當地拼法或 QID, 查不到名稱或跨語言連結時, 單一語言版本的搜尋結果不足以判定其他版本也沒有該條目

官方文件可參閱 [SiteMatrix](https://www.mediawiki.org/wiki/Extension:SiteMatrix) 與 [MediaWiki 搜尋 API](https://www.mediawiki.org/wiki/API:Search)
