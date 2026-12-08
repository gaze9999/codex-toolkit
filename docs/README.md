# 文件索引

根目錄 [README](../README.md) 提供使用方式與目錄用途, 此處依操作目的分類

| 分類 | 文件 | 內容 |
|---|---|---|
| 市集 | [市集](marketplace.md) | 加入市集, 圖案與版本, 原生更新 |
| 市集 | [Plugins](plugins.md) | 依任務領域選用外掛, Catalog 欄位與檢查 |
| 市集 | [Skills](skills.md) | 自訂 Skill 清單與使用位置 |
| 市集 | [版本與發布](releases.md) | 整包 / 元件版本, 來源 Tag 與 Python 工具資產 |
| 工具 | [文件驗證](../skills/document-production/SKILL.md)、[投影量測](../skills/projection-check/SKILL.md) | 各 Skill 的 Rust CLI、MCP 操作與建置條件 |
| 工具 | [Decisions](../tools/decisions/README.md)、[視覺預覽](../tools/visual-runtime/README.md)、[工作區比對](../tools/workspace-inspection/README.md) | 依任務選用原生 CLI 或 stdio MCP |
| 工具 | [跨工作區產出物盤點](../tools/agent-artifact-audit/README.md) | 備份辨識, 可刪規則, 選取清單與中斷復原 |
| 工具 | [程式碼健檢](../tools/code-health/README.md) | 模組圖, 未使用候選, 重複片段與函式統計, 共用 Rust, CLI 與 MCP 入口 |
| 工具 | [開發產物清理](../tools/work-artifact-cleanup/README.md) | 預覽, 隔離與清除開發快取及中間產物 |
| 工具 | [Token 計數](../tools/token-count/README.md) | 計算檔案或文字的 token 數, 比較編碼與上下文預算 |
| 工具 | [Angular 檢查](../tools/angular-checks/README.md) | 盤點 Nx 元件、比對表單欄位或檢查變更影響 |
| 工具 | [HTML 報告](../tools/report-html/README.md) | 將結構化 JSON 報告轉為可離線開啟的 HTML |
| 工具 | [Markdown 檢查](../tools/markdown-checks/README.md) | 結構差異, context brief 檢查, 變更影響分類與雜湊保護的同步寫入 |
| 使用教學 | [Local Documents](usage/local-documents.md) | 擷取, OCR, Markdown 定位與安全寫入 |
| 使用教學 | [維基百科跨語言查詢](usage/wikipedia.md) | 查詢各語言版本並以指定語言整理原文 |
| 使用教學 | [Jev](usage/jev.md) | 候選 context 排序, 有限評估與診斷 |

操作說明放在根目錄 `docs/`, Skill 內部指令, 專案範本與套件 metadata 所需的 README 留在所屬來源
MCP runtime, 帳戶與用戶端註冊由安裝者自己的設定工具處理, 第三方授權來源見[授權索引](third-party.md)
