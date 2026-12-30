---
name: news
description: Fetch and summarize Taiwan news from Google RSS feeds
always: true
---

# news

Fetch and summarize Taiwan news from Google RSS feeds in Traditional Chinese.

## Script

```
~/.nullclaw/skills/news/bin/news
```

Rust (`crates/news`). The Python was removed on 2026-08-02; recover it from
git history if a rollback is ever needed. Publish the binary with
`tools/install-skill.sh news`, never by hand.

## Usage

```
~/.nullclaw/skills/news/bin/news --deliver-to 7972814626
~/.nullclaw/skills/news/bin/news shadow-ai        # 直連 AI 段只寫檔、不投遞，見「AI 直連來源」
~/.nullclaw/skills/news/bin/news shadow-guide     # 做當天的正式 AI 段，寫檔供稍後的投遞使用，見「主看影片＋原文」
~/.nullclaw/skills/news/bin/news audit [YYYY-MM-DD] [--story N]   # 核對某天的 AI 段（預設今天）：每則重點與原文並列、退稿原因、連結狀態、過去 7 天疑似重複、該次執行的統計；只讀不寫
```

## Options

- `--lang LANG` — Language (default: zh)
- `--deliver-to CHAT_ID` — Send output directly to Telegram chat instead of printing to stdout
- `--account ACCOUNT` — Telegram bot account name (default: main)
- `--account-topics` — Read topics from `~/.nullclaw/news-topics.json` by account (used by cron)
- `--topics TOPICS` — Comma-separated custom topics (overrides account-topics)

## Topic Management

Users can manage their own news subscriptions via conversation. When a user asks about their topics or wants to add/remove topics, run the management subcommand and reply with the result.

Triggers and commands:
- "我訂閱了什麼" / "我的新聞主題" / "看看我訂閱的新聞" → `~/.nullclaw/skills/news/bin/news manage list --account ACCOUNT --deliver-to CHAT_ID`
- "加新聞主題 X" / "新增主題 X" / "訂閱 X" → `~/.nullclaw/skills/news/bin/news manage add --account ACCOUNT --topic X --deliver-to CHAT_ID`
- "移除主題 X" / "取消訂閱 X" / "刪除主題 X" / "不要 X 新聞" → `~/.nullclaw/skills/news/bin/news manage remove --account ACCOUNT --topic X --deliver-to CHAT_ID`

Replace ACCOUNT with the bot account name and CHAT_ID with the user's Telegram chat ID.

## Prompt

Fetch these four RSS feeds (the `when:1d` parameter is critical — it filters to last 24 hours only):

1. https://news.google.com/rss/search?q=AI+when:1d&hl=zh-TW&gl=TW&ceid=TW:zh-Hant
2. https://news.google.com/rss/search?q=artificial+intelligence+OpenAI+Anthropic+Claude+Gemini+DeepMind+when:1d&hl=en-US&gl=US&ceid=US:en
3. https://news.google.com/rss/search?q=科技+半導體+晶片+when:1d&hl=zh-TW&gl=TW&ceid=TW:zh-Hant
4. https://news.google.com/rss?hl=zh-TW&gl=TW&ceid=TW:zh-Hant

IMPORTANT rules for summarizing:
- Only include news from the last 24 hours. Ignore evergreen/old articles.
- Feed 1 + Feed 2 are your PRIMARY sources for the AI section. Feed 2 is English — translate headlines to Traditional Chinese.
- Feed 3 is for the tech/semiconductor section.
- Feed 4 is for general/breaking news.
- The AI section should ALWAYS have content — if feeds 1+2 return results, there IS AI news today.
- Do NOT say "今日無相關新聞" unless a feed literally returns zero items.

Summarize in Traditional Chinese. Output is validated to ensure ≥80% CJK characters per bullet and reject common English adverbs (e.g., "increasingly", "significantly"). Only proper nouns may remain in English.

📰 早安新聞摘要

**🤖 AI 人工智慧**
- （列出所有 AI 相關項目，不限數量，合併中英文來源，去重）
- （涵蓋：大模型發布、企業AI應用、AI政策監管、AI安全、AI投資併購）

**💻 科技 & 半導體**
- （列出半導體、晶片、消費電子、遊戲、太空科技等非AI科技新聞，不限數量）

**🌏 重大新聞**（最多3則）
- （最重要的3則非科技新聞）

今日重點一句話：（一句話總結今日最重要的事）

## 韌性

腳本會把較長的 LLM 工作切成小階段，避免主機在中途中斷後必須整段重跑。每個完成的子階段會寫入磁碟快取；下一次執行會從已完成的範圍接續。

分段策略：

- **預設新聞模式（`summarize_llm`）**：AI 區塊先做確定性的事件群集去重，再切成兩半（Level 2）。每半是一個 LLM 呼叫（約 14-30 秒）。若某半失敗（逾時、非 0 exit、空 stdout），只把失敗的半段再切成兩個 quarter（Level 3）。若 quarter 仍失敗，整次執行會告警並中止（不再遞迴）。科技與一般新聞維持單次 LLM 呼叫。
- **自訂主題模式（`summarize_llm_custom`，由 `--account-topics` 使用）**：每個主題各跑一次 LLM，依序執行。單一主題失敗時，該主題退回原始標題列表並告警；其他主題繼續送出。
- **逾時自動重試（一次）**：任何 LLM 呼叫若是 *逾時*（rc=124，供應商在 stream 開始後卡住、無輸出）會自動重試一次，再退回降級。只重試逾時——驗證失敗、空 stdout、其他非 0 exit 屬確定性失敗，不重試。重試使用較短的 `LLM_RETRY_TIMEOUT_SECS`（預設 30 秒，可用 `NEWS_LLM_RETRY_TIMEOUT` 覆寫），且當 cron 剩餘 wall-clock（`NULLCLAW_SKILL_TIMEOUT` / `NULLCLAW_SKILL_STARTED`）不足以容納重試時直接跳過，避免拖過 cron kill window。trace：`llm_agent_retry`、`llm_agent_retry_skipped_budget`。
- **形狀不合格重試（一次；自訂主題、科技／重大新聞、AI 每個批次）**：當模型交回「- #N 分析／評論」而不是「- #N 標題」時，marker 閘會過、只有 shape 閘擋得住——同一問題重問只會拿到同一篇分析，所以重試改用**改寫過的 prompt**（明說「你上次輸出的是分析與評論；只輸出 - #N 標題」），預算管制與 timeout 重試相同。第二次仍不合格就照舊處理第一次的回覆（主題與科技／重大新聞退回原始列表並告警，AI 批次再切半）。trace：`llm_agent_reformat_retry`、`llm_agent_reformat_skipped_budget`、`custom_topic_reformat_retry_ok`／`_failed`（主題）、`section_reformat_retry_ok`／`_failed`（區段，AI 另帶 `range`）。

AI 預設新聞去重：

AI 區塊在切半前先做確定性群集。標題會移除 Google News 的尾端 ` - Source`，再抽出 Latin token 與 CJK 字元 bigram；兩則新聞會和既有群集的第一則候選新聞比較，token 重疊數達 `_CLUSTER_OVERLAP = 2` 才歸入同一事件群集。群集的 seed token 不會隨後續新聞擴張，避免不同事件靠累積詞彙串接在一起。群集按來源數排序，代表越多來源報導越重要。每日摘要每個群集只保留 1 則，直接採用該群集中的第一則候選新聞，不再依來源名稱做分類或分支。

CJK bigram 通用詞過濾：常見的中文填充詞（`公司`、`發布`、`布新`、`新產`、`產品`、`股價`、`上漲`、`下跌`）會在 `_CJK_STOP_BIGRAMS` 中被排除，避免「甲公司發布新產品」與「乙公司發布新產品」這類完全無關的標題被視為同一事件。清單由觀察累積，若 trace 中發現新的過度群集模式，請更新 `crates/news/src/text.rs` 中的 `CJK_STOP_BIGRAMS`。

這個去重在 LLM 分段前完成，所以同一事件不會分散到兩個 half。執行時會寫入 `cluster_dedup` trace，欄位包含 `before`、`after`、`clusters_total`、`clusters_kept`。

LLM 事件去重（完整三層）：

1. **P0 共用 `DEDUP_RULES`**：default section（tech/general）、AI substage、custom-topic 的 LLM prompt 共用「同事件合併 / 同主題不同事件保留」規則；免費源優先僅為 prompt 文字指引（`pick_representatives` / post-dedup keep 皆採 LLM 順序第一則 — Codex S4 永久 skip 程式端免費源 ranking）。
2. **P1 soft pair hints**（pre-LLM）：對 numbered 候選用 `_topic_words` 算**獨立 pair**，**`overlap >= 4`** 才注入 `可能同事件候選：#A+#B`。hint 列表不做傳遞合群。LLM 仍最終選擇。`NEWS_LLM_DEDUP_HINTS=0` 關閉。trace：`llm_dedup_hints`。套用：default tech/general、**AI substage**、custom-topic。
3. **P2 post-select hard dedup**（post-LLM 安全網）：marker 驗證通過後、precheck 前，**只對 LLM 已選的 `#N`** 做 hard 合併。門檻 **`overlap >= 4`**。演算法是 **greedy 保序**（依 LLM 輸出順序；與已保留則 overlap≥4 則丟），**不做** union-find / 連通分量。`NEWS_LLM_POST_DEDUP=0` 關閉。trace：`llm_post_dedup`。在這之前，同一 `#N` 重複出現的 bullet 只留第一則（不受該開關影響，翻譯重寫的回覆也套用；trace：`llm_repeated_marker_dropped`）。若砍完後則數低於 `pick` 下限且仍非空：記 `post_dedup_underfill`，再做一次 **deterministic refill**（從未被 LLM 選過的 numbered 候選補滿；與每個已保留項 overlap 皆 `<4` 才可補；**不**復活 P2 砍掉的 id、**不**二次 LLM）。trace：`post_dedup_refill`。套用：default tech/general、AI substage、custom-topic。
4. **P3 cross-half LLM same-event vote ensemble**（AI 區、翻譯後、跨半安全網）：兩半選稿+翻譯
   合流後、送出前，把合流清單解析成原子 story block，對**同一 prompt 併發取樣 N 次**
   （`CROSS_DEDUP_SAMPLES=7`，受 `CROSS_DEDUP_MAX_INFLIGHT=3` 節流 + 錯開啟動以去相關），
   各樣本獨立解析；把每個樣本的分組拆成無序 pair、跨樣本計票（一個樣本對同一 pair 至多一票），
   只保留得票 `>= K`（`CROSS_DEDUP_VOTE_K=3`）的 pair。用 union-find **只對通過票數的 pair**
   建連通分量（票數門檻是防 bridge 誤併的唯一守門，絕不對原始 model 分組做傳遞閉包）；每組保留
   一則、原子移除其餘（含 paywall 續行）。保留者由**程式決定**（可存取 > paywall，再取最小索引），
   **不採信 LLM 的 `keep`**。理由：單一樣本很不穩（實測明確重複召回僅 40–60%、20–50% 回空、
   20–30% 含假 pair）；N=7/K=3 把明確重複召回拉到 ~68%、任一假 pair 降到 ~3%（跨語言需世界知識的
   困難同事件仍僅 ~9% 完整合併——那是標題缺實體的 judgment 限制，換 embedding 實測無效）。**只做 AI 區**
   （tech/general/custom 不含）。判定用 LLM 語義（非 token overlap——確定性 overlap 在翻譯後中文
   標題分不出同事件 vs 同主題）。安全網不變量：壞樣本（失敗/逾時/回應不合法）貢獻零票、**不中止
   其餘樣本**；成功樣本過少（`ok_count < min_ok = (N*(K-1))//K + 1`，N=7/K=3 即 5）→ **放棄整段
   不去重**（併發樣本共用 provider、失敗相關，少數倖存樣本一致是弱證據，寧留重複不誤刪）；崩塌熔斷
   （移除 > `CROSS_DEDUP_MAX_DROP_RATIO=0.40` 的 block）→ 整段 passthrough；任何情況都不使 run 失敗。
   `NEWS_CROSS_DEDUP=0` 整層關閉、`NEWS_CROSS_DEDUP_N=1` 退回單樣本（keep 仍由程式決定，非位元級還原）
   （call-time 讀取，honors `~/.nullclaw/.env`）。trace：`cross_dedup_llm`
   （`n`/`k`/`ok_samples`/`samples`/`votes`/`kept`/`dropped`/`before`/`after`/`groups`/`rejected`）、
   `cross_dedup_skipped`（`parse_failed` / `too_few_blocks`）。
5. **語言閘**：default / AI / custom 在 post-dedup（含 refill）與 precheck 之後、送出前，皆跑 `_language_validation_passed`；不合格則 `_translate_selected_section`（避免 refill 塞入未翻譯英文 RSS 標題）。
6. **AI 主題分區（P3 之後、渲染前、AI 區、實驗性）**：對 P3 去重後的 AI bullet 用一次 LLM
   分類到固定主題（產品發布／研究突破／產業資本／政策監管／其他），每主題 ≥2 則才印 `▸` 標題，
   單則歸無標題平列尾。**只做 AI 區**，只重排不去重、不丟稿。分類失敗/逾時/預算不足/長度超限
   → 整段回平列。`NEWS_AI_THEME=off|shadow|render`（預設 off；shadow 送平列僅記錄；render 才分區）。
   trace：`ai_theme`。

Env（去重相關）：

| 變數 | 預設 | 作用 |
|------|------|------|
| `NEWS_LLM_DEDUP_HINTS` | on（`!=0`） | `=0` 關閉 P1 soft pair hints |
| `NEWS_LLM_POST_DEDUP` | on（`!=0`） | `=0` 關閉 P2 hard dedup + underfill refill |
| `NEWS_CROSS_DEDUP` | on（`!=0`） | `=0` 關閉 P3 cross-half LLM 同事件去重（AI 區） |
| `NEWS_CROSS_DEDUP_N` | 7 | P3 併發取樣次數；`=1` 退回單樣本；上限 `CROSS_DEDUP_MAX_SAMPLES=12` |
| `NEWS_CROSS_DEDUP_K` | 3 | P3 一個 pair 需要的跨樣本票數門檻（成功樣本 < `min_ok` 時整段放棄） |
| `NEWS_AI_THEME` | `off` | `shadow`=分類但送平列（量測）；`render`=依主題分區。預設 off |

**Codex 裁決為永久 skip**（非單方面省略；見 `docs/reviews/news-llm-dedup-codex-skips-verdict.md`）：

- **S1** 全量 tech/general 套 `_CLUSTER_OVERLAP=2` pre-cluster：fixture `1∩3=2` 會誤併同主題不同事件；overlap≥4 的 pre-cluster 又與 P1/P2 重複且會在 LLM 前不可逆縮候選 → 維持 P1 hints + P2 greedy。
- **S2** `overlap≥3 + entity lexicon`：fixture `1∩2=3`（美光/三星）會誤連不同事件；entity 詞表無法分辨同實體不同事件 → 門檻維持 ≥4、無 lexicon。
- **S4** 程式端免費源 ranking：屬編輯政策非事件正確性；硬編碼 source 名單會隨付費牆變化失效 → 只保留 prompt 文字偏好。
- **S6** 無第四條未接路徑：default / AI / custom 已對齊 P0+P1+P2（含 custom 路徑 post-dedup 後語言閘，與 AI/default 一致）。

科技、重大新聞的 feed 平常一定有內容，所以抓到 0 則視為上游故障：隔 `NEWS_FEED_RETRY_PAUSE` 秒（預設 5）重抓，最多 2 次。仍是 0 則時，該區寫「新聞來源暫時抓不到，這一區今天缺漏」（不寫 `今日無相關新聞`），發告警 `section_feed_empty`；其他區照常送出，狀態仍是 `ok`。每次落空的原因記在 trace `section_feed_empty`。

快取：`~/.nullclaw/.news-cache/<YYYY-MM-DD>/<variant>-<range>.txt`。AI 預設新聞分段使用 `AI_SUBSTAGE_CACHE_VARIANT` variant（值見 `crates/news/src/config.rs`，這裡不抄寫以免過期），避免重用舊版分段快取——prompt 或 cached-output 語意變更時 bump variant 即可讓當日舊快取失效。鍵為 `(date, variant, range)`。腳本啟動時會清除 7 天以前的子目錄；需要時可手動刪除。每個 AI 段與自訂主題的快取旁有 `<快取檔名>.links.json` sidecar（Google 連結 → 媒體網址），命中快取的 run 靠它讓 `protected_name_lost` 觀察照常運作；sidecar 寫不進去時整筆快取不寫（trace：`news_cache_write_skipped`），沒有 sidecar 的舊快取照常重播。注意：快取存的是**渲染後的文字**，連結格式改變後，當天先前寫下的快取仍會重播舊格式。

送出長度處理：

- Telegram 長度以 Markdown 可見文字估算，不用原始 URL byte 數。這可避免 Google News RSS 長 URL 讓實際可讀摘要被誤判過長。
- 若原始 Markdown 太長，腳本會依行切成多段 Telegram 訊息。`digest_delivery_split` trace 會記錄段數與原始/可見字元數。
- 殘缺標題保護：模型寫的標題少於 6 個漢字、而來源標題（去掉 ` - 來源`）有 10 個以上漢字時，視為殘缺（2026-11-13 重大新聞送出只剩「川普喊」的一行）。只在來源**確定是繁體中文**時才換成來源標題：不含假名、不含 `SIMPLIFIED_ONLY` 簡體標記字，且至少含一個 `TRADITIONAL_ONLY` 繁體標記字（簡體與日文新字體都不同碼位的字）。判斷不了就保留模型原文——寧可漏修，不把日文或簡體送進繁中摘要。只看絕對下限、不看比例：英文標題的中譯本來就只有約三成長度。trace：`headline_degenerate`（`n`、`written`、`source`、`replaced`）。
- 中文標題照用：tech / general 選中的新聞，來源標題本身是中文時，一律印來源標題（去掉媒體名與尾端的版名、記者名），不用模型改寫的版本，補實體的改寫也跳過（2026-12-21「逃死」被改成「逃逸在即」、2026-12-25「追截」被改成「追撞」）。外文、簡體、日文標題，以及夾 `#` 標籤的影片標題仍用模型的版本。自訂主題與 AI 段不適用。
- 選題紀錄：tech / general 段在 dedup 前記下模型對每個 `#N` 寫了什麼、原始 feed 標題是什麼，事後不必重抓 Google 就能對照。trace：`section_picks`（`section`、`picks[{n, source, written}]`）。
- Markdown 字元中和：標題中的 `*` 與 `_` 在送至 Telegram 前會換成全形 `＊` / `＿`，避免 Markdown 解析失敗（例如「長科*成關鍵受惠股」這類台股除權息標示）。僅針對新聞條目本文，不影響區段標題與連結語法。
- 版塊雜訊行剝除：LLM 版塊輸出偶爾夾帶純 `[括號:標記]` 雜訊行（如 `[hint_picked:none]`、`[cat_dedup:0]`——非本 repo 產生，模型自發吐出）。其底線會使該分塊未配對而 Markdown 安全預檢失敗、整份降級純文字（`[🔗]` 連結攤成長 URL）。`_attach_numbered_links` 在附連結前丟棄「整行僅為 `[...]`」的行（保留 `**區段標題**`、`#N` bullet、`[🔗]` 連結語法、`　↳` paywall 續行），trace：`section_noise_dropped`（含丟棄數與樣本）。僅擋整行標記；行內或無括號雜訊仍由上述 Markdown 預檢降級兜底。
- 簡體字轉正體：模型漏出的簡體字在最終文字送出前（預設摘要、自訂主題、shadow 檔）轉成台灣正體，不多叫模型，連結網址與反引號內容不動，沒有簡體字的文字逐 byte 不變，模型回覆與快取保留原文；trace：`simplified_converted`（`lines`、`chars`、`samples`）。
- Markdown 預檢 + 純文字降級：送出前會檢查每個分塊是否能通過 Telegram Markdown 解析（檢查未配對的 `*` / `_` / `` ` ``、跨塊未閉合的連結括號等）。若任一分塊不安全，整份摘要會降級為純文字送出（`parse_mode=None`），確保整體交付的原子性：要嘛全部以 Markdown 送出，要嘛全部純文字，避免「分塊 1 送出成功，分塊 2 失敗導致 cron 重試又重送分塊 1」。`digest_markdown_unsafe_fallback` trace 會記錄發生降級時的不安全分塊編號。

## AI 直連來源（`NEWS_AI_SOURCES`，預設仍是 Google）

AI 段可以從 Google News RSS 改成直連媒體 feed，設計見
`docs/specs/2026-11-17-news-ai-direct-feeds-design.md`。

- 切換：環境變數 `NEWS_AI_SOURCES`，每次 run 讀取。**未設或空字串 = `google`**，行為與之前逐位元組相同。
  `direct` = AI 段只讀直連 feed。其他值（打錯字）→ 告警 `news_ai_sources_invalid`，照常用 Google，
  marker 維持 `ok`（`degraded` 在 `retry_once` 下會重送整份 digest）。只影響預設 digest，自訂主題不讀它。
  cron job 沒有單獨的環境變數，所以設在 `~/.nullclaw/.env`：news 每次 run 自己讀這個檔，不必重啟
  nullclaw；刪掉那一行，下次 run 就退回 Google。所有跑預設 digest 的 job 會一起切換，告警送到各 job
  自己的 `--deliver-to`，所以先確認這些 job 都送到 operator 的聊天室。
- 來源清單是 operator 設定：`~/.nullclaw/news-ai-feeds.json`，程式不內建任何 feed。
  每個 feed 必填 `name`、`url`、`max_items`；選填 `kind: "techmeme"`（還原原媒體與原文連結）
  與 `naive_date_offset: "±HH:MM"`（日期不帶時區的 feed 用，例如 iThome 是 `+08:00`）。
  頂層必填 `max_age_hours`、`feeds_deadline_secs`。未知欄位一律報錯。
- 每則依序歸入一個桶：malformed → undated → future（超過現在 1 小時）→ stale →
  invalid_link（含 `news.google.com` 連結）→ capped → kept；trace `ai_direct_feeds` 記每個 feed
  的 outcome 與各桶數量，設定檔讀不到時記 `{config_error, feeds: [], total_kept: 0}`。
- `direct` 全部 feed 都空、或設定檔有問題 → 告警 `ai_direct_feeds_empty`，AI 段顯示 `今日無相關新聞`，
  科技與重大新聞照送，marker `ok`。**不會**默默退回 Google。
- `direct` 的 AI 連結本身就是媒體網址，precheck 不做 Google 解碼；付費牆替代搜尋照舊。
  AI 段快取用獨立 variant（`AI_SUBSTAGE_CACHE_VARIANT_DIRECT`），兩種模式不會互相重播。
- 每次 digest 都記一筆 `ai_section_rendered {stories, links_total, links_google, ai_sources}`，
  `stories` 數的是 `- ` 開頭的故事行（不算主題標題與 `↳` 續行），供切換門檻比對。
- **Shadow：`news shadow-ai`**（切換前的比對用，規格 §6）。只建 AI 段、只讀直連 feed
  （與 `direct` 投遞同一套 substage / precheck / 跨批去重 / 主題，同一個 direct 快取 variant），
  把渲染後的 AI 段寫到 `~/.nullclaw/.news-shadow/<YYYY-MM-DD>.md`（台北日期，與 digest 同一日期來源；
  先寫暫存檔再 rename，同日重跑整檔覆蓋）。**不投遞**：沒有 `--deliver-to` / `--account`，
  帶任何參數都是 usage error（exit 2）；stdout 只有 marker，診斷走 stderr。
  - 告警靜音：所有告警只寫 trace 事件 `news_alert_silenced {reason, detail, detail_chars}`，
    **不寫** `news-failures.log`、**不發** Telegram。
  - 整個 process 的每筆 trace 都帶 `"ai_sources": "shadow"`（含背景執行緒；`ai_section_rendered`
    原本的 `ai_sources` 也被覆寫成 `shadow`）。投遞的 run 不會有這個標記。
  - 每次 run 一筆 `ai_sources_shadow {path, outcome, stories, links_total, links_google, elapsed_ms}`；
    `outcome` = `ok` | `empty` | `exhausted` | `write_failed`（後者另有 `error`）。
  - Marker：有至少一則故事 → `ok`；AI 段空（設定檔缺/壞、feed 全空、沒挑到）或 Level-3 生成失敗 →
    `degraded`（檔案照寫，失敗時寫一行「（AI 段未產生：ai_substage_level3_failed）」）；
    檔案寫不出去 → exit 1、不印 marker。
  - Cron：另開一個 job（`skill_contract`、`repair_policy = none`、自己的 timeout），排在當天
    投遞 job 跑完之後；時間由 operator 決定，本 repo 不預設排程。直連 feed 清單一樣讀
    `~/.nullclaw/news-ai-feeds.json`。同日若之後再以 `direct` 投遞，會重播 shadow 寫下的 direct 快取。

## 主看影片＋原文（`shadow-guide`，正式 AI 段）

AI 段改由一個外部每日影片領頭：影片連結 → 它的每個題目各附可讀的原文 → 我們的補充。
設定在 `~/.nullclaw/news-ai-guide.json`（頻道 feed 與它掛掉時改讀的頻道頁、標題前綴、搜尋來源、補充則數與方向），缺檔即失敗。

**投遞**：`shadow-guide` 自己不送，只寫當天的檔；預設 digest（無自訂主題）投遞時把當天這份檔放在最前面，後接科技與重大新聞（一則訊息放不下時，後者另起一則），
所以它的 cron 要排在投遞 job 之前。當天檔案不存在、壞掉，或沒有任何一則有來源 → 改用上面「AI 直連來源」的 AI 段照常送出，並告警 `ai_guide_unusable`。
沒有設定檔的機器不跑 guide，照舊用直連／Google 的 AI 段，不告警。trace：`ai_guide_delivered`。

- 只用影片的標題、連結與章節標題當索引；說明文字、字幕、聲音都不進 prompt（作者要求勿作為生成素材）。
  每句重點只根據這次實際開啟的網頁寫。
- 連結必須真的開得起來：打不開、付費牆、內文太短、搜尋結果超過 7 天的都不用；沒有就寫「❌ 沒找到可靠來源」。
  不用的網頁記下網址與原因（trace `guide_page_unusable`）。「請開啟 JavaScript」這類驗證頁字眼只在內文很短時才算驗證頁：長文裡的互動圖表也會有這句。
- 每個開得起來的網頁先由 `reviewer` 單獨判定「講的是不是題目那件事」（配對時模型只看得到標題）：不是就換下一個候選，都不是就寫「❌ 沒找到可靠來源」；
  它沒回答時保留該頁，交給後面的審稿（trace `guide_page_rejected`）。
- 每則標題與重點過兩關：數字必須在網頁上（`5.5億` 對得上 `$550 million`），再由兩次獨立複核（意見不同加第三次）投票。
  複核必須指出錯字並引原文，只能找錯、不能改稿；沒過就帶著錯處重寫，最多三版，仍沒過只留連結
  （trace `guide_summary_rejected`）。
- 最後一關由 Claude Code（設定的 `reviewer`，用本機登入的帳號、不給工具）一次審完全部：
  `NO` 帶著錯處重寫後再審一次，第二次仍沒過（或寫稿模型寫不出來）的由 Claude 自己依原文補寫一次，數字與字數照樣檢查、再另開一次審過才印，否則退回原題目＋連結；`PAGE`（網頁講的是別件事）連結也拿掉。它沒回答或漏審的，重點一律不印，並標 `degraded`。
  判定與被退的原稿在 audit 檔的 `review`，Claude 補寫的標 `by_reviewer`；用量在 trace `guide_review_answer`。
- 寫稿與審稿共用的三條：資安新聞要寫受影響的版本或範圍與修補了沒（內文有寫的話）；廠商、作者或報告自己的說法要寫明是誰說的；標題講的事重點裡要交代。違反任一條，審稿就是 `NO`。
- 補充與影片題目重複者排除，也排除過去 7 天報過的（含影片那一段）；這 7 天的檔已印過的同一個網址，由程式直接擋掉。
- 寫稿模型規劃搜尋、比對候選、挑補充時，若回覆裡沒有可用的答案（例如只有一段工具呼叫），同一題再問一次（trace `guide_asked_again`）；呼叫本身失敗或逾時則不重問。
- 每題只附最好的一個連結（原始出處優先；只找到二手報導時，順著它附的論文或 GitHub 連結找原文，原文要含題目的所有名稱與數字才採用；原文講的不是這則新聞時，退回原本那篇報導），重點兩句、130 字以內，超過就退回重寫。
- 寫到 `~/.nullclaw/.news-shadow/<YYYY-MM-DD>-guide.md`；旁邊的 `-guide.audit.json` 存每句與它依據的原文，供人工審稿。`degraded`＝影片 feed 讀不到、補充挑選失敗，或完全沒有內容。
- 搜尋來源除了關鍵字新聞搜尋，也放一個只收高分文章的 Hacker News 查詢（`search_by_date` 加 `numericFilters=points>50`）：它只用產品名去查，題目換了說法也找得到原文；新聞搜尋的時間範圍和 7 天上限一致（`when:7d`）。
- 題目是論文時另查 arXiv 與 Hugging Face 的論文搜尋（`kind: papers`，依語意排序，連結指向 arXiv）；只配到打不開的報導時，拿報導標題裡的專有名稱（如 `3DGameAgentBench`）再查一次。
- 每題查了什麼、選了什麼：trace `guide_topic`；整次結果：`ai_guide_shadow`。

## Failure alerts (hard rule)

Whenever the skill cannot send the full intended news — this includes any
silent quality degradation — it alerts the operator. Two channels, both
attempted on every failure:

1. Append to `~/.nullclaw/news-failures.log` (plain text, append-only,
   rotated at 1 MiB). This is the durable record and survives Telegram
   outages.
2. Best-effort Telegram message to the same chat the news would have gone
   to (`fail_on_delivery_error=False`, never raises).

唯一例外是 `news shadow-ai`：它不是投遞，告警只寫 trace（`news_alert_silenced`），
兩個通道都不走。

每則告警的 `detail` 會附上同一 `(reason, account)` 在過去 30 天的累計次數
（`_recent_failure_count`，例如「此告警近30天已出現 5 次」），讓慢性問題
（例如某模型反覆 thinking-stall 逾時）在告警本身就能被看見，而不是看起來像
一次性事件。資料來源就是上面的 `news-failures.log`，不需額外的 metrics 系統。

Coverage matrix (every path that ends without the full intended news):

| Failure | Behavior |
|---|---|
| 當天的 `shadow-guide` 檔不能用 | Alert（`ai_guide_unusable`）；改用 feeds 的 AI 段照常送出。 |
| All RSS feeds returned 0 items | Alert + exit 1, no digest sent；當天的 guide 檔可用時只告警，guide 照送。 |
| AI Level 3 quarter still fails | Alert + exit 1, no digest sent. |
| Tech / general fell back to non-LLM bullets | Alert; digest still ships with degraded section. |
| 模型在選完的新聞後面附上粗體小標的說明（未選理由等） | 從該小標起整段丟棄，其餘照送，不告警；trace `section_notes_dropped`。 |
| Custom-topic fell back to raw listing | Alert (`custom_topics_fell_back` or `all_custom_topics_failed`); digest still ships. 細節帶 `topic=reason`（例：`富人=shape_validation`、`節稅=timeout after 60s`），最多 5 個主題——這幾種 reason 的下一步不同，混成「LLM failed」就看不出來。 |
| 任一分塊 Markdown 不安全 | 整份降級為純文字送出，正常交付（`digest_markdown_unsafe_fallback` trace）。 |
| Telegram send failed | Alert via the on-disk log (Telegram itself is down); exit 1. |
| Uncaught exception in main() | Alert with truncated traceback; exit 1. |

檢查單次執行狀態：

```bash
cat ~/.nullclaw/news-failures.log
nullclaw cron trace <job_id_prefix> --event news_failure
nullclaw cron trace <job_id_prefix> --event cluster_dedup
nullclaw cron trace <job_id_prefix> --event ai_substage
```

## Content prechecking

The skill sees only RSS titles, so a strong title on paywalled/thin/promo content used
to slip through. Two-tier prechecking (`crates/news/src/quality.rs`) handles it with a **three-way
verdict** per item — `keep`, `drop`, or `title_only`:

- **Tier 1 (every run, no network):** at the dedup site, drops deny-listed **sources** and
  items whose raw title carries a `deny_authors` name. Promo/listicle judgement is left to
  the LLM + Tier 2 (the body-tuned patterns over-match short legitimate titles like
  `限時降息`, so they must not hard-gate titles); curated person names are the one
  title-level exception, and they gate before dedup, before the LLM, and before every
  fallback listing (all of which feed from the same Tier-1 output).
- **Tier 2 (only the LLM-picked items, before link attach):** decodes each picked Google
  News link to its real publisher URL (headless `batchexecute`, no browser), then:
  - **drop** — deny source/domain (e.g. `chinatimes.com`) or marketing/PR/listicle body.
  - **drop (`media`)** — the decoded URL's path has a whole segment `podcast`/`podcasts`/
    `audio`/`video`/`videos` (case-insensitive; a slug like `video-china-…` does not count).
    An audio/video page has no text to read, so it is dropped before any fetch — and before
    the paywall rule, so a paywalled player page is dropped, not kept title-only. Decided from
    the path alone, so the verdict does not depend on fetch success; counted under
    `drop_reasons` in the `quality_tier2` trace.
  - **title_only** — paywalled/truncated reputable source (e.g. Nikkei/FT). The item is
    **kept**; the LLM's already-Chinese bullet stays as-is (we don't drop it, and we don't
    overwrite it with the raw RSS headline — that would inject English/Japanese past the
    Traditional-Chinese language gate). Counted separately in the trace.
  - **keep** — everything else (LLM bullet retained).
  Runs inside each section function while the `#N` identity still exists, so links stay correct.
- **Rendered links are publisher URLs, not Google redirects.** Every surviving pick (keep /
  title_only) whose decode succeeded is rendered with its publisher URL; only an undecoded pick
  (decode failed, or still pending at the Tier-2 deadline) keeps its `news.google.com/rss/articles/…`
  link. Reason: Google answers that redirect, followed from a phone, with its "automated
  queries" page — reproduced on two phones on mobile networks (2026-11-17). No extra network
  call: the decode already happens for the checks above. A decoded URL that is not `http(s)`
  with a host, or contains whitespace, a control character, `(`, `)` or `\`, falls back to the
  Google link because it would break the `[🔗](…)` Markdown. trace: `links_decoded`
  (`section`, `decoded`, `total` = surviving picks).

**Deterministic** — a paywalled source is always `title_only` whether the body fetch
succeeds or fails (no network-timing nondeterminism). Decode/fetch failure for an unknown
source is `keep` (fail-open). An all-paywalled batch renders headlines, never an empty
section or a false failure.

**Source policy lives in config, not code** — the module ships EMPTY deny/paywall seeds
(no hardcoded publishers). Policy is read from `~/.nullclaw/news-quality-sources.json`
`{"trusted":[...],"deny":[...],"deny_domains":[...],"deny_authors":[...],"paywall_domains":[...]}`:
`deny`/`deny_domains` → drop; `deny_authors` → drop (Tier 1 matches the raw title; Tier 2
also matches the first 400 chars of the body excerpt, where `記者X／台北報導`-style bylines
live, and removes the bullet after selection — items without an excerpt stay, because a
byline that never entered an excerpt never surfaced in a digest headline either, the
enrichment pass reading the same pool); `paywall_domains` → title_only (keep LLM bullet).
Host matching
is suffix-aware (`ft.com` matches `www.ft.com`, not `craft.com`). The repo's working policy
(e.g. `chinatimes.com` deny; Nikkei/FT paywall) lives in that file, so it is operator-owned
and removable without editing source. Because config is union-only (it cannot *remove* a code
seed), keeping seeds empty is what makes any entry removable.

**Starter `paywall_domains`** (add to the config file per host — NOT seeded in code):
```json
{"paywall_domains": ["nytimes.com","cn.nytimes.com","wsj.com","cn.wsj.com","ft.com",
  "ftchinese.com","bloomberg.com","economist.com","nikkei.com","asia.nikkei.com",
  "barrons.com","washingtonpost.com","newyorker.com","wired.com","theatlantic.com"]}
```

**A metered paywall is invisible to the body check — only the host list stops it.**
Measured 2026-08-12 against `theatlantic.com/technology/2026/08/openai-hacks-panic/688264/`
through the real precheck path: `word_count=2195`, `truncated=false`, no paywall marker,
verdict `(Keep, None)`. The Atlantic serves a *crawler* the entire article and applies its
wall to a *browser*, via a counter the fetcher never trips. The page's only `Sign In` /
`Subscribe` strings are nav chrome, not the `subscribe to read` / `continue reading`
wording `PAYWALL_MARKERS` looks for. That host list is hand-maintained and can only ever be
updated after the fact.

**Since 2026-12-22 the body check also reads the page's own declaration**: a JSON-LD article
node with `isAccessibleForFree: false` is `paywalled` without a list entry
(`quality::declares_not_free`). A metered publisher that declares nothing still needs the list.
And a replacement candidate whose page cannot be fetched is never offered as free:
`theinformation.com` answers this fetcher 403, which is how it shipped as the "free" version of
a Verge story on 2026-12-19.

**Paywall free-replacement (double bullet)** — when a `title_only` (paywalled) item
survives selection (i.e. it was the only coverage of its story), the skill searches Google
News RSS and Bing News RSS (keyless) by the headline keywords for a FREE same-story article
from a *different* host, dedupes exact-title hits across sources, translates the winner's
title to Traditional Chinese, and renders a **double bullet**: the free replacement on top,
then a continuation line carrying the original paywalled headline + a
`⚠️ 付費牆（原文需訂閱）` note. If no free replacement is found (or the lookup times out /
errors), it degrades to a single paywalled bullet + the same note — never a hard failure.
A footer `ℹ️ 本次含 N 則付費牆新聞（原文需訂閱）` counts paywalled *stories* (once each). The
lookup is bounded and defensive (any exception → no replacement), preserving the exit-0
contract. Trace: `paywall_replacement_found`, `paywall_replace_deadline`, `paywall_notice`.
Env knobs: `NEWS_PAYWALL_REPLACE=0` disables the lookup (note-only);
`NEWS_PAYWALL_REPLACE_DEADLINE` (default 20s), `NEWS_PAYWALL_REPLACE_MAX` (default 4) bound it;
`NEWS_PAYWALL_REPLACE_SOURCES` (default `google,bing`) selects which RSS indexes to query;
`NEWS_PAYWALL_REPLACE_BING_MKT` (default: unset — auto) pins Bing's market parameter.

**The query is the searchable part of the headline, and the index is chosen by its
script.** Both rules exist because the 2026-09-16 WSJ pick got a bare headline and nothing
else — no replacement *and* no summary — for a story five Chinese outlets had covered.

*Lead-ins are dropped.* Google News splits a query on `：`/`|` and whitespace and **ANDs**
the fragments, so a standing label stops being a label and becomes a required term only the
outlet that ran the exclusive uses. Measured the same day, zh-TW edition:

| query | items |
|---|---|
| `獨家：台積電2奈米提前量產` | 0 |
| `台積電2奈米提前量產` | 7 |
| `【獨家】台積電2奈米提前量產` | 0 |
| `獨家：美國施壓墨西哥阻擋中國` | 0 |
| `美國施壓墨西哥阻擋中國` | 5 |
| `Exclusive \| U.S. Pressures Mexico to Box Out China's AI Hardware Exports` (en-US) | 1 |
| `U.S. Pressures Mexico to Box Out China's AI Hardware Exports` (en-US) | 3 |

`text::replacement_query` strips the source suffix, then any standing lead-in, repeatedly
(`Video: Opinion \| …` stacks two). Brackets are gated on the label being *known*: a
bracket is also how a headline names the work it is about, and `《Apex英雄》9/22聯動…`
stripped blindly becomes `9/22聯動…`. The bare-label and dangling-close forms
(`華爾街日報》…`) have their own guards for the same reason. Search-only — the digest shows
the headline the model wrote.

*The edition follows the query's language.* An edition is a language filter, not a region
preference, and the two are nearly disjoint: a Chinese query returned items in zh-TW and
**0 in en-US in 8 of 8** cases, while 22 of 25 real English headlines from the day's feeds
returned **0 in the zh-TW edition**. So a Chinese query goes to zh-TW only, and an English
one goes to **both** — en-US for the English coverage and zh-TW for the *Chinese rewrite*
of the same story, which is what the cross-language judge exists to accept. Dropping the
second edition would silently retire that path. Bing's `mkt` follows the same rule (the
exposed story: 0 items under `en-US`, 9 under `zh-TW`), unless
`NEWS_PAYWALL_REPLACE_BING_MKT` pins it.

**Cross-language replacement** — the same-story gate is three-valued, not a boolean.
`topic_words` emits Latin runs for English and CJK *bigrams* for Chinese, and no Latin run
can equal a bigram, so an English original and a Chinese candidate intersect in exactly
**zero** tokens however plainly they report the same event — a property of the alphabets,
not of the stories. Measured 2026-08-12: Wired's *A New Trick Reveals AI Models' Inner
Thoughts* against TechNews' *AI「內心戲」全曝光？新技術破解大模型推理軌跡…*, which cites
the Wired piece as its source, scored 0. (Even `AI` cannot bridge it — two characters,
where `topic_words` keeps Latin runs of three or more.) Such a pair is therefore
`Undecidable` and settled by **one** model call that answers "same event?" and returns the
Traditional Chinese headline together — replacing the translation call rather than adding
to it, so the pass's wall-clock budget is unchanged. Same-script pairs keep the free,
network-free token gate. `NEWS_PAYWALL_REPLACE_CROSS_LANG=0` restores the old behaviour
(every cross-language candidate rejected). Trace: `paywall_cross_lang_judge`, and
`paywall_replacement_found` carries `cross_lang`.

**Paywalled-article summary (last resort)** — when an item has a paywall host *and* no free
replacement was found, the skill fetches the article and asks for a 2–3 line Traditional
Chinese summary, rendered as `　↳ ` continuation lines under the headline so the chunker
keeps them together. It runs only on entries with no replacement (a link the reader can
open beats this repo restating the paid one), and it re-fetches because a listed paywall
host short-circuits `precheck_action` on the host check and never fetches a body at all.
A body under `NEWS_PAYWALL_SUMMARY_MIN_WORDS` (default 120) is treated as a stub and
skipped — that is what separates a metered publisher, which hands a crawler the whole
piece, from a hard one, which hands it nav chrome. The Chinese-character floor is applied
**per line**: a model that half-complies by returning one English sentence among Chinese
ones would pass a whole-block check and inject English past the section language gate,
which has already run by then. Env knobs: `NEWS_PAYWALL_SUMMARY=0` disables it,
`NEWS_PAYWALL_SUMMARY_MIN_WORDS` (default 120), `NEWS_PAYWALL_SUMMARY_BODY_CHARS`
(default 8000) bounds what the model is shown. It shares the replacement pass's deadline.
Trace: `paywall_summary`, `paywall_summary_skipped`, `paywall_summary_deadline`,
`paywall_summary_agent`.

Note this pushes a rewrite of paid content rather than only a link to it. That is a
deliberate trade for a personal digest, and it is why the summary is last-resort rather
than the default.

Env knobs: `NEWS_PRECHECK=0` disables both tiers; `NEWS_PRECHECK_DECODE_TIMEOUT`,
`NEWS_PRECHECK_FETCH_TIMEOUT`, `NEWS_PRECHECK_DEADLINE`, `NEWS_PRECHECK_WORKERS` bound latency
(the deadline force-cancels stragglers so wall-clock is capped). Trace events
`quality_tier1` / `quality_tier2` record counts, drops, and title_only conversions.

## Cron jobs

All six jobs are Taipei time (`tz_offset_s = 28800`). Recorded from cron.db on
2026-09-02 — the four `--account-topics` jobs used to store the same Taipei
hours as UTC (`tz_offset_s = 0`) and shipped at 16:33 / 16:36 Taipei; fixed with
`nullclaw cron update <id> --tz +08:00`. Cron expressions are NOT UTC by
default in nullclaw, so verify before copying any of these:

| job | expression (with `--tz +08:00`) | deliver |
|---|---|---|
| `skill-75e98cbb` | `30 8 * * 1-5` | plain → `7972814626` |
| `skill-563f90ef` | `33 8 * * 1-5` | `--account ping --account-topics` |
| `skill-d9040340` | `36 8 * * 1-5` | `--account nunu --account-topics` |
| `skill-bdac50a8` | `0 13 * * 6,0` | plain weekend → `7972814626` |
| `skill-c42671e3` | `3 13 * * 6,0` | ping weekend `--account-topics` |
| `skill-d0c4924c` | `3 13 * * 6,0` | nunu weekend `--account-topics` |

Effective Taipei times: weekdays 08:30 / 08:33 / 08:36; weekends 13:00 / 13:03
(two accounts). Authoritative check:
`SELECT expression, tz_offset_s FROM cron_jobs WHERE skill_name='news'`.

## Notes

- Delivery: Telegram `7972814626`
- `## Script` runs as `job_type=skill` in cron (no LLM needed for RSS headlines)
- `## Prompt` is used when invoked interactively in Claude Code (LLM summarization)
- Cron verification: use scheduler-owned `skill_contract` with `retry_once`
- After delivery confirmation, cron runs emit `[skill-status:ok|failed]` and `[trace:<NULLCLAW_JOB_ID>]` on separate stdout lines
