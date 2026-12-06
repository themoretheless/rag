# План оптимизаций rag-mcp — ревизия 2026-12-05

Проверенный по коду список из 500+ пунктов. Приоритеты: **P0** — влияет на
качество ответа или надёжность сейчас; **P1** — заметный выигрыш/паритет;
**P2** — полировка; **P3** — по реальной нагрузке. Объём: **S** <200 строк,
**M** 200–1000, **L** >1000.

Каждый пункт опирается на `файл:строка` текущего дерева или на документ-источник.
Пункт без доказательства в файл не попадает.

## Как пользоваться

- **Что здесь есть:** 512 пунктов `O-001 … O-512` в 39 разделах, от retrieval до
  сборки. Каждый — в формате `приоритет | объём | что сделать — проверить: чем`.
- **С чего начать:** раздел «Приоритетная выжимка» ниже — 20 пунктов с наибольшим
  эффектом на строку работы. Остальное брать по разделу, когда трогаешь подсистему.
- **Счёт и проверка:** `grep -cE '^- \[[ x]\] \*\*O-[0-9]+\*\*' docs/OPTIMIZATION_PLAN_20261205.md`
  (сейчас 512) и `grep -oE 'O-[0-9]+' … | sort | uniq -d` — пересечения только в
  перекрёстных ссылках, определения уникальны.
- **Откуда структурные цифры:** `python3 scripts/refactor_metrics.py` (сам печатает
  `buckets:`): `facf533` → 149 172 / 21 620 / 5 162, >80=255 (218 `src/` + 37 `crates/`);
  HEAD `b85f068` → 71 170 / 140 714 / 7 222, >80=317 >100=222 >200=58; рабочее дерево
  2026-12-05 → 71 952 / 142 481 / 7 286, >80=320 >100=226 >200=60. До замера на
  отчепленном дереве цифры не воспроизводимы: скан живого дерева занимает ~минуту и два
  прогона расходятся. Границы бакетов не пересчитывают `--long` через `awk` — отступ в
  `%5d` добавляет по 6 функций на каждом пороге.
- **Как проверять ссылки на файлы.** В пунктах встречаются сокращения без префикса
  (`bin/eval.rs` = `src/bin/eval.rs`, `refactor/BACKLOG.md` = `docs/refactor/BACKLOG.md`,
  `src/api/types.ts` = `web-svelte/src/api/types.ts`): при машинной сверке ссылок их нужно
  разрешать префиксами `src/`, `docs/`, `crates/*/src/`, `web-svelte/`, `scripts/`. Единственная
  ссылка без существующего файла — `src/db/store.rs`: это путь до переноса хранилища в
  `crates/rag-store-duckdb` (коммит `5d65f9a`), оставлен намеренно и объяснён в
  `docs/refactor/INVENTORY.md` под `## Historical record` (см. O-509).

- **Чего здесь нет:** пунктов «на вырост». Если под утверждение нет файла, замера или
  документа, оно не стало пунктом — см. §0, где разбор двух прежних списков.
- **Сроки не обещаны.** `S/M/L` — объём правки, не дата. Порядок задаёт приоритет.

## 0. Почему этот документ заменил прежние

Два существующих источника противоречат текущему состоянию. Проверено 2026-12-05:

| Утверждение источника | Факт в коде |
|---|---|
| `improvement-plan.md` §1 «Нет реранкинга — приоритет P0» | **Сделано.** `src/rerank/mod.rs` (545 стр.), провайдеры `OpenAiCompatReranker:133`, `OllamaReranker:253`, jina в `RerankProviderKind:425`, подключено к поиску через `SearchCommand.rerank` (`src/retrieval.rs:53`) |
| `improvement-plan.md` §2 «офисных форматов нет» | **Сделано.** `src/ooxml.rs` (933 стр.): `extract_docx:229`, `extract_xlsx:616` |
| `improvement-plan.md` §3 «Нет веб-ингестии — P1» | **Сделано.** `src/ingest.rs:265 async fn ingest_url` |
| `improvement-plan.md` §4 «сервер сам не умеет трансформацию запросов», «HyDE припаркован P2» | **Сделано.** `src/retrieval.rs:62,93` поле `hyde`, `run_query_transforms:892`, multi-leg `:727` |
| `improvement-plan.md` §5 «parent-child уже предлагался» | **Сделано.** `src/document_indexer.rs:346,352` + колонка `crates/rag-store-duckdb/src/db/store.rs:1526,1574` |
| `improvement-plan.md` §6 «Основной backend без watcher» | **Сделано.** `src/watch.rs` (620 стр.), `notify = "8"` (`Cargo.toml:109`) |
| `improvement-plan.md` §7 «tokenizer chars/4» | **Частично.** `tokenizers = 0.23.2` в default-фичах (`Cargo.toml:33,143`) — см. O-071…O-074 про фактическое использование |
| `docs/BACKLOG_500.md`, пункты 101–500 (400 «открытых») | **Шаблон.** Ровно 25 различных трёхсловных зачинов × по 16 повторов = 400 («Add structured diagnostics for X», «Add dry-run support for X»…) («Add structured diagnostics for X», «Add dry-run support for X»…) без привязки к коду. Реальны только 1–100. ROADMAP прямо называет файл «historical input» |

Проверенные **отсутствующие** возможности (это настоящие разрывы, не выдумка):
Чанкинг кода через AST (**не** «tree-sitter отсутствует»: `crates/rag-code-intel/Cargo.toml:30-53`
подключает tree-sitter 0.27.1 и 17 грамматик, индекс символов их реально использует —
`code_index/ruby.rs:703`, `powershell.rs:584`. Блокер из докстринга
`src/chunking/code_structure.rs:1` — «not available in the offline build environment» —
устарел: корневой крейт зависит от `rag-code-intel` (`Cargo.toml:38,100`), грамматики
доступны чанкеру уже сейчас). pptx (явно отвергнут: `src/file_ingest/tests.rs:283`
assert `!is_supported_source("slides.pptx")`), нативный PDF-парсер (только
`run_pdftotext`, `src/file_ingest.rs:270`), локальный ONNX кросс-энкодер,
ANN/HNSW, dual-index фоновый reembed, семантический кэш ответов, RAGAS-адаптер.

## 1. Retrieval: качество ранжирования

- [ ] **O-001** | P1 | M | Прогнать A/B реранкинга на живом корпусе: сейчас провайдер есть, но нет измеренного прироста nDCG/recall@k после `apply_rerank_scores` (`src/rerank/mod.rs:61`) — проверить: `src/bin/eval.rs:340` на замороженном датасете. **Измерено 2026-12-05:** A/B уже есть и закоммичен — `data/eval/repository-v1.rerank-mock-compare.json`: mock-rerank поднимает macro recall 0.6667→0.8750, RR 0.4840→0.8264, nDCG 0.5296→0.8388 (12 запросов улучшены), но роняет `remote-auth-en` (recall 1.0→0.0, rr 0.25→0.0). Артефакт устарел относительно датасета — см. O-510. **Переснято 2026-12-06 на актуальном хэше `38bb9156…`** (mock, `--warmup 1 --repeat 3`), финальная пересъёмка после фикса детерминизма O-512: macro recall 0.6250→0.8750, RR 0.3819→0.7604, nDCG 0.4426→0.7898; регрессии: `mcp-connect` (recall 1.0→0.0), `review-atomic-code` и `review-recovery-ru` (RR 1.0→0.5). Сторона A воспроизводима между прогонами (O-512 закрыт) и совпадает запрос-в-запрос в обоих A/B-артефактах. Остаток: прогон на реальном rerank-провайдере
- [ ] **O-002** | P1 | S | Дефолт `rerank` остаётся `None`→выключен (`src/retrieval.rs:53`); ввести конфигурируемый дефолт по классу запроса — проверить: eval-гейт перед включением. **Измеренный контрпример (2026-12-05):** mock-rerank улучшает 12 запросов из 24 и обнуляет кросс-лингвальный `remote-auth-en` (`data/eval/repository-v1.rerank-mock-compare.json`), поэтому гейт перед включением обязателен; `evaluate_compare` уже падает на регрессиях, если задан `--min-recall-at-k`/`--min-mrr` (`src/bin/eval.rs:372-379`)
- [x] **O-003** | P1 | M | ~~Кандидатный пул для реранка не настраивается отдельно от top-k~~ **Закрыто кодом (проверено 2026-12-05):** `rerank_top_n` = `RAG_RERANK_TOP_N`, дефолт 50 (`crates/rag-store-duckdb/src/config.rs:155`), 11 обращений, включая `src/retrieval.rs`. Остаток — замер латентности p95 + recall (снять после закрытия O-480)
- [ ] **O-004** | P2 | S | `truncate_candidate` (`src/rerank/mod.rs:94`) режет по символам, не по токенам — для CJK/кода обрезает контекст решения — проверить: сравнение скоринга на длинных чанках
- [ ] **O-005** | P2 | M | Нет graceful-деградации при таймауте rerank-провайдера внутри одного запроса (ошибка провайдера отлична от «недоступен») — проверить: fault-injection тест
- [ ] **O-006** | P2 | S | Кэш скоринга `(query_hash, chunk_hash) → score` для повторяющихся пар — проверить: hit-rate метрика
- [ ] **O-007** | P1 | M | Добавить listwise-режим реранка вместо pointwise (текущий `apply_rerank_scores` применяет скор по элементам) — проверить: nDCG на eval-сете
- [ ] **O-008** | P2 | M | Не экспортируется скор реранка в `SearchHit` для отладки ранжирования — проверить: поле в JSON-ответе + юнит-тест
- [ ] **O-009** | P2 | S | Метрика «изменение порядка после реранка» (Kendall τ до/после) — проверить: телеметрия вызова
- [ ] **O-010** | P1 | M | Sigmoid-нормализация rerank-скоров провайдеров разного типа (0..1 vs logits) перед смешиванием с RRF — проверить: калибровка на парном датасете
- [ ] **O-011** | P2 | M | Реранк не применяется к legs `multi_query_search` до слияния — проверить: сравнение fuse-then-rerank vs rerank-then-fuse
- [ ] **O-012** | P2 | S | Бюджет на реранк по числу запросов к провайдеру (защита от деградации при большом top-k) — проверить: load-тест
- [ ] **O-013** | P1 | M | Learned fusion вместо ручного RRF: обучить веса legs на существующих label-датасетах — проверить: A/B через eval
- [ ] **O-014** | P2 | S | Настроить `rrf_k` по классу корпуса (код vs проза) вместо константы — проверить: recall@10 по типам
- [ ] **O-015** | P2 | M | Убрать клонирование каждого хита в RRF (`docs/refactor/PLAN.md`, Stage 5: «RRF clones every hit») — проверить: профиль до/после
- [ ] **O-016** | P2 | S | Deterministic tie-break при равных RRF-скорах — проверить: повтор одного запроса 20 раз
- [ ] **O-017** | P1 | M | Calibration score: сопоставить скор векторного косинуса с вероятностью релевантности по label-корпусу — проверить: reliability diagram
- [ ] **O-018** | P2 | S | Порог отсечения нерелевантных хитов до реранка (сейчас всё идёт в провайдер) — проверить: латентность vs recall
- [ ] **O-019** | P2 | M | Цитирование: char-offsets есть, но нет предложения «какое предложение внутри чанка ответило» — проверить: judge-оценка полноты цитат
- [ ] **O-020** | P2 | S | Boost точного совпадения заголовка уже есть (`BACKLOG_500` 55) — добавить затухание boost по длине заголовка — проверить: A/B
- [ ] **O-021** | P2 | S | Раздельные веса BM25-полей (title/body/path/tags) вместо единого — проверить: nDCG
- [ ] **O-022** | P3 | M | Функция потерь под задачу (ranking loss) на накопленных judge-оценках — проверить: held-out eval
- [ ] **O-023** | P2 | S | Diversity-шаг после реранга: diversity применяется до реранга (`src/retrieval.rs`) — проверить: coverage@k
- [ ] **O-024** | P2 | M | Recency-вес должен применяться к коду иначе, чем к заметкам (свежесть индекса ≠ важность) — проверить: выборка
- [ ] **O-025** | P2 | S | Отдельная стратегия для URI-запросов (поиск по пути файла) — проверить: точность на code-запросах
- [ ] **O-026** | P2 | S | Guard: не пускать в реранк пустой/мусорный кандидат (нулевые чанки, заглушки) — проверить: фильтр-тест
- [ ] **O-027** | P2 | M | Метрика «latency budget exceeded» по стадиям (embed → lex → vec → fuse → rerank → pack) — проверить: `src/mcp`/timing-реестр
- [ ] **O-028** | P2 | S | Экспортировать per-stage тайминги в HTTP-ответе по флаг-запросу — проверить: отладочный режим
- [ ] **O-029** | P1 | M | Пакетный запрос к rerank-провайдеру ( батч пар, а не N вызовов) — проверить: число HTTP-вызовов на запрос
- [ ] **O-030** | P2 | S | Retry с экспоненциальным backoff для 429/5xx у реранк-провайдера — проверить: fault-тест

## 2. Понимание запроса

- [ ] **O-031** | P2 | S | HyDE уже есть (`src/retrieval.rs:682`), но нет порога «когда включать» — включить по классификатору вопроса — проверить: A/B
- [ ] **O-032** | P2 | M | Кэш HyDE-генерации по хэшу запроса (сейчас каждый раз LLM-вызов) — проверить: hit-rate
- [ ] **O-033** | P2 | S | Query classification: fact-lookup vs browse vs code vs temporal — разные пайплайны — проверить: точность на labeled set
- [ ] **O-034** | P2 | M | Декомпозиция составного вопроса на подзапросы с последующим слиянием — проверить: recall на мультихоп-датасете
- [ ] **O-035** | P2 | S | Термин-экспансия через словарь корпуса (синонимы из существующих тегов) — проверить: lex recall
- [ ] **O-036** | P2 | S | Морфология/лемматизация для RU в FTS (стеммер выбран для EN) — проверить: сравнение по RU-датасету
- [ ] **O-037** | P3 | M | Нейронный ретрай (reformulate) при пустом ответе — проверить: доля спасённых запросов
- [ ] **O-038** | P2 | S | Защита от prompt-injection в пользовательском запросе до отправки в LLM-реврайт — проверить: adversarial тест
- [ ] **O-039** | P2 | S | Лимит длины/числа реврайтов (`run_query_transforms:892`) — проверить: бюджет токенов
- [ ] **O-040** | P2 | M | Обратная связь: какие реврайты дали найденные хиты (для обучения стратегии) — проверить: телеметрия
- [ ] **O-041** | P2 | S | Раздельные эмбеддинги «query»/«passage» при поддержке провайдера — проверить: recall@k
- [ ] **O-042** | P2 | S | Обучение модели на коротких запросах (telegraphic) — проверить: выборка
- [ ] **O-043** | P2 | M | Time-aware parsing («последние 3 дня») в структурированный фильтр — проверить: temporal eval

## 3. Эмбеддинги и векторный слой

- [ ] **O-044** | P1 | L | Dual-index фоновый reembed: старые векторы обслуживают поиск, новые пишутся параллельно, атомарный flip (`improvement-plan.md` §13; `dual_index` в коде не найден) — проверить: поиск доступен всю миграцию
- [ ] **O-045** | P1 | M | Прогресс reembed уже есть (`src/maintain/refresh.rs:654 reembed_batches`), но смена модели требует uncapped-прохода — добавить приостановку/возобновление — проверить: kill/restart без потери
- [ ] **O-046** | P2 | S | Приоритетная очередь reembed по «горячим» документам (часто ищутся) — проверить: покрытие топ-запросов
- [ ] **O-047** | P1 | M | Векторы хранятся как JSON-текст (`docs/refactor/BACKLOG.md`: −7% insert после FLOAT[] cast; «embeddings stored as JSON text»). Уточнение 2026-12-05: `CAST(? AS FLOAT[])` в `crates/rag-store-duckdb` уже нет (0 совпадений), запись идёт `owned_embedding_json` (`db/store.rs:556`), рядом — бинарный путь `Cell::Vec` через `BridgeEmbedder` (`db/store.rs:687`); JSON-текст как причина −7% остаётся — перейти на Arrow `ListArray`/appender — проверить: bit-exactness тест + docs/s
- [ ] **O-048** | P2 | S | Dimensionality reduction (Matryoshka) как опция для холодного корпуса — проверить: recall vs RAM
- [ ] **O-049** | P3 | L | ANN/HNSW по-прежнему отсутствует (`hnsw` в коде не найден) — только по гейту ROADMAP: 300 ms p95 на двух релизных прогонах; текущий замер 133.98 ms на 100 111 чанках — проверить: бенчмарк. **Уточнение гейта (2026-12-05):** CI-фикстура (`data/eval/hybrid-fixture-v1.json`, 10 документов) даёт p95 6.40 ms и не способна породить срабатывание 300 ms; масштабе evidence — `docs/RETRIEVAL_EVALUATION.md:200-210` (10 111 → 48.83 ms, 100 111 → 133.98 ms), пороги задаются флагами `--max-p95-ms`/`--max-rss-mib`/`--min-throughput-qps`, а `chunk_threshold` объявлен observation-only (`src/bin/eval.rs:121-122`), так что lex-прогон не может выдумать ANN-рекомендацию
- [ ] **O-050** | P2 | M | PQ/бинарная квантизация как дешёвая промежуточная ступень перед ANN — проверить: recall/память
- [ ] **O-051** | P2 | S | Пакетный вызов embedding-провайдера с адаптивным размером (сейчас ≤64/64, `ROADMAP` Ingest) — проверить: throughput
- [ ] **O-052** | P2 | S | Retries/backoff для 429 у embedding-провайдера (`RAG_EMBED_CONCURRENCY`) — проверить: fault-тест
- [ ] **O-053** | P2 | M | Дедуп эмбеддингов identical-content (один текст → один вектор, ссылки) — проверить: размер БД
- [ ] **O-054** | P1 | M | Identity-гейт при смене base_url уже есть (`ROADMAP`), но fingerprint не покрывает смену препроцессинга — проверить: миграция не роняет поиск
- [ ] **O-055** | P2 | S | Метрика «доля чанков без вектора» в `status` — проверить: aggregate query
- [ ] **O-056** | P2 | S | Калибровка `calibrate` под активную модель (`crates/rag-code-intel/src/calibration.rs`) для порогов — проверить: ROC
- [ ] **O-057** | P2 | M | Гибридный scale-гейт: selective scopes не читают глобальный кэш снапшота (`ROADMAP`) — добавить метрику hit-rate по scope — проверить: телеметрия

## 4. Парсинг и форматы

- [ ] **O-058** | P1 | M | PDF остаётся внешним Poppler (`src/file_ingest.rs:270 run_pdftotext`) — добавить библиотечный путь (lopdf/pdfium) с сохранением структуры заголовков — проверить: порядок чтения на тестовом PDF
- [ ] **O-059** | P1 | S | pptx явно не поддерживается (`src/file_ingest/tests.rs:283`) — добавить `extract_pptx` в `src/ooxml.rs` по образцу docx — проверить: извлечение слайдов + заметки
- [ ] **O-060** | P2 | M | Таблицы в PDF теряются (pdftotext layout-режим частичен) — таблица → Markdown — проверить:Golden-файл
- [ ] **O-061** | P1 | M | HTML: tag-strip → readability-подобное извлечение основного контента (`improvement-plan.md` §2) — проверить: шум/навигация удаляется
- [ ] **O-062** | P2 | S | robots.txt + allowlist для `ingest_url` (`src/ingest.rs:265`) — проверить: тест на отказ
- [ ] **O-063** | P2 | M | Shallow-crawl (глубина 1–2) поверх `ingest_url` — проверить: дедуп по content-hash
- [ ] **O-064** | P2 | S | Content-hash дедуп при веб-ингестии уже на уровне корпуса — проверить: повторный fetch не создаёт документ
- [ ] **O-065** | P2 | M | xlsx: несколько листов (`src/ooxml.rs:616`, `xlsx_sheet_rows:500`) — проверить: заголовки колонок попадают в чанк
- [ ] **O-066** | P2 | S | docx: нумерованные списки/вложенность заголовков (`extract_docx:229` возвращает `(String, usize)`) — проверить: структура
- [ ] **O-067** | P3 | L | OCR для сканов/изображений через внешний конвертер (по образцу Poppler) — проверить: точность на выборке
- [ ] **O-068** | P3 | M | epub/mobi — проверить: паритет с md
- [ ] **O-069** | P2 | S | ipynb: ячейки с outputs как отдельные чанки — проверить: структуру
- [ ] **O-070** | P2 | S | Отчёт о неполном извлечении (объекты, формулы, macros) вместо молчаливой тишины — проверить: diagnostics

## 5. Токенизация и контекст-упаковка

- [ ] **O-071** | P1 | S | `tokenizers` объявлен в default-фичах (`Cargo.toml:33,143`), но `RAG_TOKENIZER_JSON` читается вне Config (`docs/refactor/BACKLOG.md` §Store) — перенести в `Config::from_env` — проверить: env-гейт теста
- [ ] **O-072** | P2 | S | Проверить, что `estimate_tokens` реально использует HF-токенизатор, а не `chars/4` fallback — проверить: тест на CJK-строке
- [ ] **O-073** | P2 | S | Калибровка под активную LLM (окно модели ≠ окно токенизатора) — проверить: per-model тест
- [ ] **O-074** | P2 | S | Метрика «оценка vs фактические токены» для judge/compile — проверить: телеметрия
- [ ] **O-075** | P1 | M | `pack_context` под токен-бюджет: приоритизация по вкладу в ответ, а не по рангу — проверить: faithfulness при том же бюджете
- [ ] **O-076** | P2 | S | Перекрывающиеся чанки при упаковке не дедуплируются — проверить: дубли в промпте
- [ ] **O-077** | P2 | S | Резерв на цитаты/structuring в бюджете — проверить: отсутствие обрезки ответа

## 6. Чанкинг

- [ ] **O-078** | P1 | M | Чанкер кода (`src/chunking/code_structure.rs`) сам маскирует скобки вместо переиспользования tree-sitter, который **уже** в дереве зависимостей и используется индексом (`crates/rag-code-intel/Cargo.toml:30-53`, `code_index/ruby.rs:703`); корневой крейт зависит от `rag-code-intel` (`Cargo.toml:38,100`), а докстринг `code_structure.rs:1` про «offline build environment» больше не соответствует сборке. Заменить ручную эвристику на грамматики: функции/классы как границы — проверить: boundary точность vs текстовый
- [ ] **O-079** | P2 | M | Снять `mask_brace_family` (`src/chunking/code_structure.rs:276`, 121 строка) и ручную обработку `rust_escaped_char_has_closing_quote` (:260) после O-078 в пользу табличного правила — проверить: golden тесты
- [ ] **O-080** | P2 | S | Вложенные функции/impl-блоки не различаются (известное ограничение из комментария) — проверить: выборка
- [ ] **O-081** | P1 | M | Шаблоны чанкинга по типу документа (Paper/Manual/Q&A, `improvement-plan.md` §5) — проверить: recall по типам
- [ ] **O-082** | P2 | S | Semantic chunking (break по сдвигу эмбеддинга) как опция для длинных прозаических корпусов — проверить: nDCG
- [ ] **O-083** | P2 | S | parent-child есть как поле (`src/document_indexer.rs:352`), но retrieval не отдаёт родителя при попадании в дочерний — включить parent-expansion (`expand_chunks`) — проверить: контекстная полнота
- [ ] **O-084** | P2 | S | Метаданные заголовочного пути (H1>H2>H3) в каждом чанке — проверить: качество ответов по секциям
- [ ] **O-085** | P2 | S | Защита от разрыва таблицы/кода посередине — проверить: эвристика + тест
- [ ] **O-086** | P2 | S | Размер окна по языку (код плотнее прозы) — проверить: recall
- [ ] **O-087** | P3 | M | Overflow-чанки: слишком большие блоки сейчас режутся — добавить отчёт — проверить: diagnostics

## 7. Граф и wikilinks

- [ ] **O-088** | P1 | M | Лимит рёбер `MAX_LINKS` — процессный глобал, читается на каждой записи документа (`docs/refactor/BACKLOG.md` §Store) — сделать полем `StoreOptions` — проверить: отсутствие глобалов в тесте
- [ ] **O-089** | P2 | S | Нормализация ключа тега: расхождение `tag://{label}` vs `tag_key` из `upsert_tag_node` (`docs/REFACTOR_PLAN.md` 0.4) — проверить: невозможность `tag://#Alpha` и `tag://alpha` одновременно
- [ ] **O-090** | P2 | M | `prune_orphan_stubs` срабатывает только при полном проходе (`skipped_cap == 0`, `docs/OPTIMISATION_AUDIT_20261002.md` Point 3) — гарантировать зачистку и при capped-прогоне — проверить: lint-счётчик стабов
- [ ] **O-091** | P2 | M | `find_exact_duplicates` (`crates/rag-store-duckdb/src/db/analytics.rs:188`) возвращает не более 50 групп: сортировка по убыванию и `groups.truncate(50.min(REPORT_LIST_CAP))` на `analytics.rs:237-242`, а не SQL `LIMIT`, как ошибочно написано в `OPTIMISATION_AUDIT` Point 2 (`find_exact_duplicate_groups` в дереве нет) — пагинация/сходимость батчами — проверить: полный дедуп корпуса
- [ ] **O-092** | P2 | S | `get_neighbors`/`get_backlinks`: нет фильтра по типу ребра — проверить: точность подвыборок
- [ ] **O-093** | P2 | M | Обход графа без мемоизации revisit на dense-узлах — проверить: время на 100k узлов
- [ ] **O-094** | P2 | S | Висячие ссылки как отдельный дешёвый режим `lint_wiki` — проверить: diff-отчёт
- [ ] **O-095** | P3 | M | Weighted edges (частота совместной встречаемости) — проверить: влияние на retrieval
- [ ] **O-096** | P2 | S | `graph_expand_search` держит corpus guard (`docs/refactor/BACKLOG.md` §Application) — вынести в read-guard — проверить: конкурентный lex-запрос во время обхода

## 8. Wiki-компиляция

- [ ] **O-097** | P1 | M | Один вход записи wiki уже есть (`app::WikiUseCase::write`), но prompts разбросаны по wiki/maintain (`docs/refactor/BACKLOG.md` §Application) — свести в `maintain/prompts.rs` — проверить: один источник истины
- [ ] **O-098** | P2 | S | `compile_source` (`src/wiki/compile.rs:8`, 123 строки) — разбить на фазы — проверить: покрытие тестами фаз
- [ ] **O-099** | P2 | M | `find_stale_wiki` (`src/wiki/stale.rs:76`, 122 строки) — инкрементальная проверка вместо полного скана — проверить: время на корпусе 77k документов
- [ ] **O-100** | P1 | M | Схема документа пишется неатомарно: `upsert_document` + проглоченные ошибки `rebuild_document_graph` (`docs/REFACTOR_PLAN.md` 0.5) — через `write_document_atomic` — проверить: транзакционный тест
- [ ] **O-101** | P2 | S | `search_wiki` (`src/mcp/wiki.rs:434`, 120 строк) — вернуть скоры и причину ранжирования — проверить: объяснимость
- [ ] **O-102** | P2 | S | Кэш компиляции по (source_hash, prompt_version) — проверить: повторный вызов без LLM
- [ ] **O-103** | P2 | M | Консолидация дублей страниц (`consolidate`) без LLM-вызова при идентичных секциях — проверить: число обращений
- [ ] **O-104** | P2 | S | Метрика «доля wiki-страниц со stale-источником» в `status` — проверить: aggregate-запрос

## 9. Knowledge graph и память

- [ ] **O-105** | P2 | S | `kg_add`/`kg_supersede`/`kg_invalidate`: нет ограничения длины значения — проверить: edge-case тест
- [ ] **O-106** | P2 | M | Темпоральные факты: интервал валидности не индексируется — индекс по `(subject, valid_from)` — проверить: план запроса
- [ ] **O-107** | P2 | S | `kg_timeline` — пагинация для длинных историй — проверить: лимит ответа
- [ ] **O-108** | P2 | M | `diary_write` (`src/diary/mod.rs:136`, 122 строки) — разбить на фазы; нормализовать теги — проверить: golden тест
- [ ] **O-109** | P2 | S | Tunnels: нет метрики «использованный tunnel» против созданного — проверить: телеметрия
- [ ] **O-110** | P2 | M | `list_memory_lifecycle_candidates` не учитывает частоту обращения — проверить: точность кандидатов на архив
- [ ] **O-111** | P3 | M | GraphRAG-style NER + community summaries — остаётся deliberate non-goal (`improvement-plan.md` §10, `ROADMAP` Non-goals); открывать только при реальном сценарии «вопрос ко всему корпусу» — проверить: сценарий

## 10. Code intelligence: Rust — ядро семантики

По требованиям 1–3 `CODE_INTELLIGENCE_PLAN.md`. Трекер `S-01…S-06` закрыт в рабочем дереве
2026-12-05 с evidence в `docs/qualification/code-intelligence-gap-close-2026-12-05`; открыты только `G-06` (производительность на admit-хосте)
и `G-07` (шире размеченный корпус) — см. O-123, O-124.

- [x] **O-112** | P0 | M | **S-01/G-01** (закрыто в рабочем дереве, evidence `docs/qualification/code-intelligence-gap-close-2026-12-05/checks.json` → `verified.compiler_test_view_actual_smoke_checks: 10`, README:19 — 1183 исходных метки сохранены на format95; скрипты `scripts/qualify_rust_compiler_determinism.py`, `audit_rust_compiler_anchors.py`; трекер `S-01 [x]`): координаты compiler-capture, propagation build-script opt-in, воспроизводимые финальные контроли и re-audit отчёта; фактическая интеграция Cargo/RA/native/MCP — проверить: повторный прогон даёт идентичные байты артефакта
- [ ] **O-113** | P1 | M | `rust_semantics.rs:1485 resolve` (121 строка) — разнести разрешение receiver/trait/UFCS по модулям — проверить: golden-тесты зелёны после разделения
- [ ] **O-114** | P2 | M | `rust_semantics.rs:1071 methods` — кешировать обзор impl-ов на единицу ревизии — проверить: время повторного запроса
- [ ] **O-115** | P2 | M | `rust_cargo.rs:155 parse_manifest` (126 строк) — property-тесты на переименованные path-зависимости и нестандартные roots — проверить: требование 1
- [ ] **O-116** | P2 | M | `rust_cargo/reexports.rs:409 walk_inner` (120 строк) — ограничить многошаговость glob-развёртки бюджетом с явным «не доказано» — проверить: исчерпание бюджета
- [ ] **O-117** | P1 | M | Macro-generated definitions остаются в перечне непройденного (`CODE_INTELLIGENCE_PLAN` compiler checkpoint, раздел Remaining) — проверить: тот же 1183-лейбл корпус
- [ ] **O-118** | P1 | M | Оставшиеся positive misses (`rust-stdarch-types` checkpoint: 68) — триаж по группам receivers/typing/cfg — проверить: замороженный miss-inventory
- [ ] **O-119** | P2 | S | Прямой поиск членов у внешних типов не верифицирован (`stdarch` checkpoint: «Direct external member lookup remains unverified») — проверить: отдельный fixture
- [ ] **O-120** | P2 | S | GAT и generic-trait сознательно исключены (`rust-associated-bounds`) — вернуть явный отказ вместо молчаливого unknown — проверить: контракт
- [ ] **O-121** | P2 | S | Отказ `?Sized`/known-unsized pointee (`rust-generic-parameters`) не различается в отчёте — проверить: причина отказа в ответе
- [ ] **O-122** | P2 | M | HRTB-колбэки остаются lexical (`rust-callback-try`: «HRTB … fail closed») — квалифицировать инстанцированные варианты — проверить: позитивный fixture
- [ ] **O-123** | P1 | M | **G-07**: более широкая независимо размеченная Rust-конфигурация/корпус при сохранении исходных 1183 меток и 18 неактивных положительных сайтов; не выдавать соответствие того же провайдера за независимую истину компилятора — проверить: новый label-set
- [ ] **O-124** | P1 | M | **G-06**: контролируемые change/RSS и compiler/peer прогоны на admit quiet-хосте (исторические busy-host медианы неприменимы) — проверить: повтор + дисперсия
- [ ] **O-125** | P2 | S | Разногласие AST vs compiler фиксируется, но не отдаётся клиенту отдельным сигналом (`rust-compiler` checkpoint) — проверить: поле в ответе MCP
- [ ] **O-126** | P2 | S | Контракт обещает «no compiler executes at query time» — добавить подтверждающую метрику в проде — проверить: телеметрия

## 11. Code intelligence: остальные языки

По списку модулей `crates/rag-code-intel/src/code_index/`.

- [ ] **O-127** | P1 | M | Python: полный control/heap/alias flow отсутствует (`PYTHON_DATA_FLOW.md` «Remaining: … heap/alias flow») — проверить: расширяемый CFG fixture
- [ ] **O-128** | P2 | M | Python: exception type/filter matching и exceptional uninitialized reads не доказаны (`PYTHON_EXCEPTION_FLOW.md` next gaps) — проверить: negative тесты
- [ ] **O-129** | P2 | S | Python: предикатная выполнимость и завершение итераций не моделируются (`PYTHON_RECEIVER_JOINS.md`) — проверить: явное ограничение в ответе
- [ ] **O-130** | P2 | M | Python: general alias/destructuring и heap-эффекты (`PYTHON_ASSIGNMENT_ORDER.md` next) — проверить: fixture
- [ ] **O-131** | P1 | M | PHP: runner configuration и datasets не покрыты (`PHPUNIT_EFFECTIVE_TESTS.md` «runner/framework execution … open») — проверить: реальный runner-прогон
- [ ] **O-132** | P2 | S | PHP: `php_docblocks.rs:173 attach` (131 строка) — разнести парсинг по видам тегов — проверить: существующие golden
- [ ] **O-133** | P2 | M | PHP: `php_names/resolve.rs:41 document` — namespace-shadowing под cfg — проверить: negative
- [ ] **O-134** | P1 | M | Java: `java.rs:598 type_lookup` (117 строк) — нет разрешения generics через надклассы — проверить: fixture
- [ ] **O-135** | P2 | M | Go: `go.rs:623 resolve` (107 строк) — интерфейсные реализации без явного `implements` — проверить: точность
- [ ] **O-136** | P2 | M | C#: `csharp.rs:978 candidates` (128 строк) — нет NuGet-зависимостей — проверить: workspace fixture
- [ ] **O-137** | P2 | S | Ruby/Perl/Lua/PowerShell/Shell walkers — нет собственных quality-корпусов (в отличие от Rust) — минимальный label-set на язык — проверить: precision/recall по языку
- [ ] **O-138** | P2 | M | SQL: `sql.rs:379 collect` и `:1397 check_literal_row` (120/107 строк) — нет кросс-миграционной трассировки колонок — проверить: diff-fixture
- [ ] **O-139** | P2 | S | `styles.rs:495 collect_js` и `translation_keys.rs` — связать ключи переводов с использованием — проверить: выборка
- [ ] **O-140** | P2 | M | Каждый language-walker — один большой `match` (`docs/refactor/BACKLOG.md`: ruby 425, csharp 402, powershell 311 строк) — visitor-фреймворк вместо переноса веток — проверить: сокращение максимального размера
- [ ] **O-141** | P2 | S | Единый контракт «поддерживается / не доказано» для всех языков (сейчас только у Rust) — проверить: матрица возможностей

## 12. Code intelligence: Git, impact, тесты

- [x] **O-142** | P0 | M | **S-05/G-05** (закрыто в рабочем дереве: регрессия на двойной заряд `crates/rag-code-intel/src/code_index/git_impact.rs:906 sparse_projection_counts_each_source_once_at_exact_file_budget`, overflow-guard `:1111`, негатив `:885`; README строка «5 Git impact — sparse boundary defect repaired»; трекер `S-05 [x]`): sparse Git capture должен считать каждый проекцированный источник один раз; before-fix регрессия; точные границы и overflow-guard — проверить: регресс на `git_impact/capture.rs:307 working`
- [x] **O-143** | P1 | M | **Закрыто (2026-12-06):** qualification-прогон с мульти-юнит Cargo-графом и dyn-dispatch-кейсом — `scripts/smoke_multi_unit_maps.py` → `MULTI_UNIT_MAPS_MCP_PASSED`, артефакт `docs/qualification/code-intelligence-gap-close-2026-12-05/multi-unit-maps/` (кросс-юнит caller резолвится `resolved_static` по `module_path` с `content_hash`; foreign-документ из чужого wing не протекает в project-скоуп; `dyn core::Greeter` не даёт ни одного proven execution claim). Попутно найден и исправлен дефект: MCP `callers`/`callees` игнорировали `project` — `CodeQuery` получил поле `project` (`crates/rag-code-intel/src/code_index.rs`), снапшот читается через `code_snapshot_in_project` (`src/mcp/analysis.rs`). Трекер `docs/code-intelligence/CODE_INTELLIGENCE_PLAN.md` ссылается на новый артефакт (строка S-07). Коммиты `fd591e8c`, `af468ab7`. Исходный текст пункта: **S-02/G-02**: source-backed bounded execution flow + subsystem maps — трекер помечен `[x]`, но ledger (`docs/qualification/code-intelligence-gap-close-2026-12-05/README.md`) квалифицирует только поддерживаемое подмножество: «1 Cargo graph … Full Cargo multi-unit/build semantics remain unqualified», «3 Traits/generics … compiler/runtime dispatch completeness remains unqualified». Остаток — именно эти границы, а не вся веха — проверить: в `docs/qualification/code-intelligence-gap-close-2026-12-05/checks.json` стоит `original_goal_complete: false`; после работы нужен qualification-прогон с мульти-юнит Cargo-графом и dispatch-кейсом вне поддерживаемого подмножества, и трекер `docs/code-intelligence/CODE_INTELLIGENCE_PLAN.md` должен ссылаться на новый артефакт, а не только на `[x]`.
- [ ] **O-144** | P1 | M | **S-03/G-03** (состояние 2026-12-05: коллектор и гейт уже в дереве — `crates/rag-code-intel/src/code_index/affected_tests.rs:26 include_runtime_coverage`, `:77-87 runtime_coverage::query` + `runtime_coverage_measured`, подключение в `src/mcp/analysis.rs`, фикстуры `tests/fixtures/code-intelligence/rust-runtime-coverage/`, трекер `S-03 [x]`. Открытый остаток — снять статус report-only: `docs/qualification/code-intelligence-gap-close-2026-12-05/README.md` строка «6 Affected tests» прямо пишет «safe omission remains false», в `checks.json` — `safe_to_skip_unlisted_tests: false`. Не переписывать готовое, а доводить гейт): нативный per-test LLVM-коллектор и admitted coverage → `affected_tests`. Незакоммиченные `crates/rag-code-intel/src/code_index/runtime_coverage.rs` (534 стр.) и `src/bin/rag_rust_coverage.rs` (286 стр.) довести, проверить и закоммитить, а не переписывать — проверить: instrumented test + MCP fallback при stale/missing
- [ ] **O-145** | P2 | S | `git_impact.rs:60 graph` (131 строка) — разделить staged/working/commit входы явными типами вместо флагов — проверить: матрица входов
- [ ] **O-146** | P2 | S | `impact.rs:132 query_with_paths` — вернуть причину отсечения при лимите работы — проверить: partial-результат
- [ ] **O-147** | P2 | S | `impact/context_walk.rs:127 walk` — перенести общий бюджет shared candidates (уже сделан для PHP) на Rust — проверить: исчерпание
- [ ] **O-148** | P2 | S | `affected_tests` всё ещё report-only: coverage-гейт подключён (O-144), но `safe_to_skip_unlisted_tests=false` и `coverage_complete=false` в самих тестах (`affected_tests.rs:452,551`) — снять пометку можно только после независимого admission-доказательства — проверить: контракт
- [ ] **O-149** | P2 | M | Unified Git-diff investigation workflow (changed APIs + impact + tests + unchecked scope) — follow-up веха — проверить: один экран/один ответ
- [ ] **O-150** | P2 | S | `dead_code.rs:5 candidates` (111 строк) и `dead_files.rs` — уточнить false positives на cfg-inactive коде — проверить: выборка
- [ ] **O-151** | P2 | S | `endpoints/clients.rs:88 collect` (128 строк) — связать вызовы клиента с маршрутами — проверить: кросс-проверку `routes.rs`
- [ ] **O-152** | P2 | S | `data_flow/arguments.rs:134 expand` (118 строк) — оформить diff value-history отдельным контрактом — проверить: frozen normalization

## 13. Code intelligence: HTTP API и визуальный explorer

- [x] **O-153** | P0 | M | **S-04/G-04** (закрыто в рабочем дереве, evidence `docs/qualification/code-intelligence-gap-close-2026-12-05`: эндпоинты `src/http_api/code_intelligence.rs:20-24` и merge `src/http_api/mod.rs:458`, роут `/code` `web-svelte/src/lib/routes.ts:70-72`, тесты view `CodeExplorerView.test.ts:69-155`, в `checks.json` — `frontend_tests: 272`/38 файла, `browser_checks: 9`, `final_gates.frontend.production_build: "pass"` (артефакт `web-svelte/dist/`), трекер `S-04 [x]`): выделенные code graph/source/impact/path HTTP-эндпоинты + навигируемый explorer. Незакоммиченное уже подключено (`src/http_api/code_intelligence.rs` 435 стр., `src/http_api/mod.rs:36` и merge в `:458`; `web-svelte/src/views/CodeExplorerView.svelte` 625 стр.; `web-svelte/src/api/endpoints/code.ts` 59 стр.) — довести auth, UI-тесты, production build и rendered workflow — проверить: реальный отрисованный сценарий
- [x] **O-154** | P1 | S | **Закрыто (проверено 2026-12-05):** все пять `/v1/code/*` в read-allowlist (`src/http_api/auth.rs:250-254`) и закреплены тестом (`src/http_api/auth.rs:1165-1169`); исторический дефект A-27 того же класса. Тот же evidence, что у O-289
- [ ] **O-155** | P2 | S | `web-svelte/src/api/types.ts` (+128 строк в диффе) — типы не должны вручную дублировать серверные контракты — проверить: паритет-тест
- [ ] **O-156** | P2 | M | Серверный layout запрещён `ROADMAP` Non-goals — убедиться, что explorer считает layout на клиенте — проверить: отсутствие layout-эндпоинта
- [ ] **O-157** | P2 | S | `GitInvestigation.svelte` (новый) — покрыть тестом (`GitInvestigation.test.ts` уже есть) все три входа diff — проверить: vitest
- [ ] **O-158** | P2 | S | Виртуализация большого графа в explorer (исторически — полный SVG rebuild на каждое изменение, `docs/REFACTOR_PLAN.md` web findings) — проверить: fps на 5k узлов

## 14. Хранилище и DuckDB

- [ ] **O-159** | P1 | M | `apply_document_meta_update` (`crates/rag-store-duckdb/src/db/store.rs:1088`, 113 строк) — один путь записи вместо «mark changed + delete chunks ×4» (`docs/refactor/PLAN.md` Write path) — проверить: число SQL-вызовов на апдейт
- [ ] **O-160** | P1 | M | `layer`/`status` — строки: `'archived'`/`'tombstone'` остались в **5** местах (не 26, как в `refactor/PLAN.md`), `ACTIVE_DOCUMENT_SQL` уже одна (`db/fts.rs:233`), `enum Layer` уже есть (`crates/rag-mcp-core/src/graph.rs:8`) — осталось завести `DocStatus` и убрать 5 литералов — проверить: компилятор покрывает ветки
- [x] **O-161** | P2 | M | ~~15 мест ручного `in_placeholders(n)`~~ **Неактуально (проверено 2026-12-05):** `in_placeholders` в `src`/`crates` — 0 совпадений; `IN (` — 2 совпадения, и то константа `ACTIVE_DOCUMENT_SQL` (`crates/rag-store-duckdb/src/db/fts.rs:233`) и `#[cfg(test)]` inline-список (`db/graph.rs:607`). Утверждение «15 мест» взято из `docs/refactor/PLAN.md`:62 и на HEAD не воспроизводится — закрыть как не требующее работы
- [ ] **O-162** | P1 | M | `Documents` — крупнейший repository (60 методов, `docs/refactor/BACKLOG.md`) — разделить по sub-concern (revisions/wiki/dedupe) — проверить: число публичных методов
- [ ] **O-163** | P2 | S | 32 вручную собранные ops-log записи (`refactor/PLAN.md` Stage 3) — единый `OpsLog::record(op, entity, payload)` — проверить: grep даёт ноль ручных конструкций
- [ ] **O-164** | P2 | S | `fetch_wiki_page_meta_items` (`crates/rag-store-duckdb/src/db/store/wiki_meta.rs:9`, 127 строк) — один aggregate-запрос вместо N+1 — проверить: счётчик запросов
- [ ] **O-165** | P1 | M | Цикл `code_index ↔ external_db` внутри одного крейта (`docs/refactor/BACKLOG.md`) — выделить общий `sql_check` — проверить: arch-тест
- [ ] **O-166** | P2 | S | `external_db/write_check.rs:309 validate_literal` (131 строка) — табличное правило вместо веток — проверить: покрытие literal-видов
- [ ] **O-167** | P2 | S | `external_db/samples.rs:36 sample` (130 строк) — ограничение объёма выборки на стороне БД — проверить: память
- [ ] **O-168** | P2 | S | `external_db/metadata.rs:48 metadata` (114 строки) — кэш метаданных соединения — проверить: повторный вызов
- [ ] **O-169** | P2 | S | Цикл `db ↔ code_index` через `DocumentWriteHook` (`refactor/PLAN.md` Stage 2) — проверить: arch-тест слоёв
- [ ] **O-170** | P2 | S | 81 поле `Config` (`crates/rag-store-duckdb/src/config.rs`) клонируется на запрос (`refactor/PLAN.md` Hot paths) — `Arc<Config>` — проверить: отсутствие deep-copy в профиле
- [ ] **O-171** | P2 | M | DuckDB 2.0 за `legacy-duckdb` feature (`docs/refactor/BACKLOG.md` §Dependencies) — ревью `zip 6.0.0`/C++ archive перед апгрейдом — проверить: build миграционных инструментов
- [ ] **O-172** | P2 | S | `vacuum_store` не встроен в maintenance loop — проверить: план обслуживания

## 15. FTS и производные индексы

- [ ] **O-173** | P1 | M | FTS не обновляется сам (`improvement-plan.md` §15) — метрика возраста FTS + алерт — проверить: stale-метрика в `status`
- [ ] **O-174** | P2 | M | Авто-реиндекс в maintenance loop вместо «почини при следующем чтении» (`ROADMAP` One-writer) — проверить: окно непригодного поиска
- [ ] **O-175** | P2 | S | `hydrate_bm25_hits` (`crates/rag-store-duckdb/src/db/fts.rs:1320`, 119 строк) — пакетная подгрузка вместо построчной — проверить: латентность lex
- [ ] **O-176** | P2 | S | `search_tf` (`db/fts.rs:1566`, 111 строк) — убрать повторный прогон упавшего вызова (lex «fallback» reruns the failed call, `refactor/PLAN.md` Hot paths) — проверить: счётчик SQL
- [ ] **O-177** | P1 | S | Расхождение scope-фильтров lex vs vector (trim только в vector, `REFACTOR_PLAN.md` 0.3) — один `LexFilters::where_sql` — проверить: регрессия с padded `wing`
- [ ] **O-178** | P2 | S | Тест-only копии `sanitize_stemmer`/`make_snippet` удалить, чтобы тесты шли через прод-код (`REFACTOR_PLAN.md` 0.3) — проверить: grep
- [ ] **O-179** | P1 | S | Stemmer-политика по языку документа (сейчас глобальная) — проверить: RU/EN смешанный корпус. **Измерено 2026-12-05, поднимает P2→P1:** запрос `remote-auth-en` (EN) с эталоном `docs/AUTHENTICATION.md` даёт recall@5 = 0.0 в lex-режиме на `data/eval/repository-v1.json`: в топ-5 `DATABASE_SYNC.md`×2, `auth.rs`×2, `README.md`, хотя ответ стоит в `AUTHENTICATION.md:11-13`; тот же факт по-английски записан в `DATABASE_SYNC.md:31-34`, и BM25 отдаёт его. В hybrid (`repository-v1.rerank-mock-compare.json`, side A) тот же запрос имеет recall 1.0 при rr 0.25 — векторная нога его спасает, но ставит 4-м. Глобальность подтверждена кодом: `fts_stemmer` — одна строка конфига на весь FTS-индекс (`src/main.rs:75` `ensure_fts(&config.fts_stemmer)`, дефолт `porter` — `README.md:180`), определение кириллицы есть только в эвристике декодирования (`crates/rag-store-duckdb/src/util/decode.rs:58-79`), не в ретривале. Приоритет изменён с причиной по правилу §Правила

## 16. Горячие пути и производительность

- [ ] **O-180** | P1 | M | Векторный снапшот строится под мьютексом Store (~4 s cold, `docs/refactor/PLAN.md` Main findings / Stage 5) — строить вне мьютекса — проверить: p95 конкурентного hybrid
- [ ] **O-181** | P2 | M | `document_id` интернировать в `u32` внутри снапшота (`refactor/PLAN.md` Stage 5) — проверить: RSS и скорость
- [ ] **O-182** | P2 | S | Метаданные подгружать только для возвращаемых хитов (`refactor/PLAN.md` Stage 5) — проверить: `finalize_hits` (`db/search.rs:117`) число рядов
- [ ] **O-183** | P1 | M | `search_vec_disk_v2` (`db/search.rs:1187`, 115 строк) — проверить профиль: нет ли лишнего полного скана при scoped-запросе — проверить: EXPLAIN + тайминг
- [ ] **O-184** | P2 | S | `attach_context` (`db/search.rs:762`, 119 строк) — отложенное присоединение контекста после top-k — проверить: латентность
- [ ] **O-185** | P2 | S | Результат инструмента парсится из JSON до 3 раз (`refactor/PLAN.md` Hot paths) — типизированный внутренний контракт — проверить: отсутствие `serde_json::from_str` в цикле
- [ ] **O-186** | P2 | S | Путь eval: bytes → JSON → struct (`refactor/BACKLOG.md` §Application — `bin/eval.rs` вызывает `db::search` прямо) — use case с timing hook — проверить: один путь
- [ ] **O-187** | P1 | M | Сборка всего workspace не влезла в 10 минут (замер 2026-12-05: `cargo check --workspace` превысил 600 s) — `[profile.dev] debug="line-tables-only"`, `debug=false` и `opt-level=1` для deps (`REFACTOR_PLAN.md` Phase 1.1) — проверить: холодное/тёплое время
- [ ] **O-188** | P2 | S | CI-кэш DuckDB (`Swatinem/rust-cache` не добавлен — `REFACTOR_PLAN.md` Phase 1.1) — проверить: длительность CI-джоба
- [ ] **O-189** | P2 | S | Размер web-бандла никогда не измерялся (`docs/refactor/BACKLOG.md` §Clients) — проверить: число в BASELINE
- [ ] **O-190** | P2 | S | End-to-end overhead MCP `tools/call` не измерен (там же) — проверить: per-call latency budget

## 17. Async и конкурентность

- [ ] **O-191** | P1 | L | ~35 инструментов в `src/mcp/analysis.rs` выполняют синхронный DuckDB/FS на tokio-воркере (`docs/refactor/PLAN.md` Main findings) — обернуть в `run_blocking` — проверить: отсутствие blocking на async-потоке
- [ ] **O-192** | P1 | L | 86 вызовов `util::blocking_section` требуют owned `Arc`-входов (`docs/refactor/BACKLOG.md` §Application) — проверить: сокращение счётчика
- [ ] **O-193** | P2 | M | Семь разных блокирующих хелперов (`refactor/PLAN.md`) — оставить два — проверить: grep по `block_in_place`
- [ ] **O-194** | P2 | S | `RAG_WORKER_THREADS` читается до появления `Config` (`refactor/BACKLOG.md` §Store) — проверить: один источник env
- [x] **O-195** | P2 | S | **Снято (2026-12-05) через O-507:** переносить в `StoreOptions` больше нечего — `RAG_DB_THREADS`/`RAG_DB_MEMORY_LIMIT` не читает ни один код (`rg` по дереву: только текст подсказки в `ResourcesView.svelte:126` и документы). Возвращать ручки можно только вместе с `StoreOptions`, а не правкой отчёта
- [ ] **O-196** | P2 | S | Фоновые циклы (auto-backup, FTS, auto-sync, watcher, sync worker) из одного `BackgroundTasks` с общим `CancellationToken` (`refactor/PLAN.md` Stage 4) — проверить: детерминированный shutdown
- [ ] **O-197** | P2 | S | `jobs.rs:271 start_source_sync_from` (110 строк) — единая политика ретенции состояний задач — проверить: terminal-safe cancel
- [ ] **O-198** | P2 | S | `sync_once` (`src/http_api/sync.rs:337`, 108 строк) — не держать блокирующий вызов в async-хендлере — проверить: профиль

## 18. HTTP/MCP API и эргономика

Поверхность: 143 MCP-инструмента (`src/mcp/*.rs`, 12 файлов), 93 маршрута `/v1/*`.

- [ ] **O-199** | P1 | M | Имена инструментов живут в 4–5 ручных списках (`docs/refactor/PLAN.md` Main findings) — одна таблица `ToolSpec` (name, access class, telemetry class, spine flag), генерирующая `access.rs`, `telemetry.rs`, `mcp/surface.rs`, `analysis_tasks.rs` — проверить: grep по литералам имён
- [ ] **O-200** | P1 | M | 20+ пар MCP/HTTP пересобирают одни команды с расходящимися лимитами/дефолтами/кодами (`refactor/PLAN.md`) — выровнять через `src/app` use cases — проверить: расширение `tests/it/parity_test.rs` (исторически 16 дрейфов)
- [ ] **O-201** | P2 | S | Шесть входов записи wiki заменить одним `WikiWriteCommand { Create|Upsert|Cas }` (`refactor/PLAN.md` Stage 4) — проверить: число pub-функций записи
- [ ] **O-202** | P2 | S | `AppError::Timeout`/`AppError::Invalid` вместо `AppError::config` для ошибок запроса (`refactor/PLAN.md` Stage 3) — проверить: коды в ответах
- [ ] **O-203** | P1 | S | MCP `data.code` attaches only for `Busy`; CAS conflict неотличим от bad input (`REFACTOR_PLAN.md` 0.7) — всегда добавлять `{"code": err.code()}` — проверить: parity-тест
- [ ] **O-204** | P2 | S | `From<reqwest::Error>` всегда даёт `Embeddings`, поэтому LLM-ошибки отчитываются как `EMBEDDINGS_ERROR` (`REFACTOR_PLAN.md` 0.8) — маппить на месте — проверить: классификация
- [ ] **O-205** | P2 | S | HTTP `find_similar` терял `wing`/`room` (`REFACTOR_PLAN.md` 0.9) — убедиться, что после миграции на `retrieval::find_similar` параметры проходят — проверить: регрессия
- [ ] **O-206** | P2 | S | Ответы не ограничены тем же лимитом, что и тела запросов (1 MiB только на запрос, `ROADMAP` Product API) — добавить cap/пагинацию ответов — проверить: большой graph-ответ
- [ ] **O-207** | P2 | M | Пакетный вызов инструментов (batch `tools/call`) для сокращения round-trip при compile-цикле — проверить: число соединений
- [ ] **O-208** | P2 | M | Стриминг длинных операций (sync, reembed, maintenance) вместо polling — проверить: задержка обнаружения прогресса
- [ ] **O-209** | P2 | S | Единый `Retry-After` для всех 503 `STORE_BUSY` (сейчас handler выставляет 1, `ROADMAP` release evidence) — проверить: заголовок
- [ ] **O-210** | P2 | S | Депрекейшн-заголовки для изменяющихся контрактов MCP/HTTP — проверить: ответ со старым полем
- [ ] **O-211** | P2 | S | `http_api/mod.rs` — router + state + auth в одном файле (`docs/refactor/BACKLOG.md` §Application) — разделить — проверить: размер файла
- [ ] **O-212** | P2 | S | Тулрейт-хелперы: `sync_once`, `source_file` (`src/http_api/retrieval.rs:54`, 119 строк) — вынести бизнес-логику в use case — проверить: тонкие хендлеры
- [ ] **O-213** | P2 | S | Сгенерированный OpenAPI/JSON-schema из `ToolSpec` для клиентов — проверить: наличие артефакта сборки
- [ ] **O-214** | P2 | S | Одинаковая идемпотентность POST-мутаций (ключ `Idempotency-Key`) — проверить: повторный запрос не создаёт дубль
- [ ] **O-215** | P2 | S | Пагинация для `list_documents`/`list_sources` с cursor вместо offset — проверить: стабильность при записи между страницами
- [ ] **O-216** | P2 | S | Фильтр-язык (wing/room/tag/time) единый для search, graph, library — проверить: одинаковые результаты на одном фильтре
- [ ] **O-217** | P2 | S | Инструменты `RAG_TOOLS=spine|full` — добавить машинночитаемый список активной поверхности в `status` — проверить: сверка с manifest
- [ ] **O-218** | P2 | S | Ошибки валидации параметров — со ссылкой на поле и допустимый диапазон — проверить: snapshot ошибок
- [ ] **O-219** | P2 | S | Версионирование контракта ответа (`api_version` в payload) для клиентов — проверить: совместимость
- [ ] **O-220** | P2 | M | Rate limiting по роли токена (не только глобальный) — проверить: 429 поведение

## 19. Архитектура и структура кода

- [ ] **O-221** | P1 | M | `Store::lock` остаётся точкой утечки сырого SQL: исторически 19 `impl Store` вне `src/db` использовали его 33 раза (`docs/REFACTOR_PLAN.md` Correction 4.4) — инвентаризировать остатки после refactor Stage 2–3 — проверить: счётчик `self.lock()` вне `db`
- [ ] **O-222** | P1 | M | Замер 2026-12-05: **245** production-методов всё ещё стоят прямо в `impl Store`, и все 245 — внутри `crates/rag-store-duckdb/src/db/` (после правки правила пути в скрипте, O-487). Колонка BASELINE «37 (8 core, 14 accessors, 15 kept for rag-mcp-ui), 0 outside» текущему дереву не соответствует. Базовая линия была 258 production-методов на `Store`, refactor перенёс в 14 repository-типов, плюс 15 `ui_compat` форвардеров (`docs/refactor/BACKLOG.md` §Store) — увести форвардеры вместе с egui-стадией — проверить: число методов на `Store`
- [ ] **O-223** | P2 | M | Архитектурный тест на направление зависимостей (`refactor/PLAN.md` Stage 2: grep `use crate::`) — завести в `tests/it` — проверить: CI падает на новом цикле
- [ ] **O-224** | P1 | M | Замер 2026-12-05 на текущем дереве (`scripts/refactor_metrics.py --long 400`, wall 69 s при load 612): **4080** production-функций, **320** длиннее 80 строк (76 в `src/`, 244 в `crates/`), **226** длиннее 100, **60** длиннее 200; «46 over 200» из `docs/refactor/BACKLOG.md` превратились в **60**, и рост не равномерный: `rag-code-intel` 30→**40**, root `src/` 5→**8**, `rag-store-duckdb` 2→**5**, `rag-mcp-ui` 9→**7** (там как раз дробили). Приоритет разбивки root-`src/`: `source_sync::sync_with_control` 322 (`src/source_sync.rs:263`), `wiki::write::write_wiki_page_attempt` 306 (`src/wiki/write.rs:189`, был `write_wiki_page_synced_command` 297), `wiki::lint::lint_wiki` 306 (`src/wiki/lint.rs:6`), `maintain_refresh` 226, `analyze_corpus` 222, плюс новый `bin/rag_rust_coverage.rs::main` 222 из незакоммиченного диффа — проверить: метрика вниз
- [ ] **O-225** | P2 | S | `main.rs:174 serve_modes` (124 строки) и `main.rs:43 async_main` (113 строки) — вынести bootstrap — проверить: размер
- [ ] **O-226** | P2 | S | `mcp/recovery.rs:257 prepare_recovery_bundle_for_import` (109 строк) — фазы валидации отдельно от записи — проверить: размер
- [ ] **O-227** | P2 | S | `analysis_tasks.rs:341 analysis_task_stats` (127 строк) — агрегаты в SQL, не в Rust — проверить: число запросов
- [ ] **O-228** | P2 | S | `gate.rs:447 freshness` (122 строки) и `gate.rs:145 shell_commands` (112 строки) — разделить правила — проверить: размер
- [ ] **O-229** | P2 | M | maintain: enum действия описан 4 раза, параметры `serde_json::Value`, 26-ручное ветвление (`refactor/PLAN.md` Main findings) — один serde-tagged enum + typed params — проверить: компилятор ловит ветки
- [ ] **O-230** | P1 | S | 5 объявленных действий maintenance не реализованы (`refactor/PLAN.md` Main findings; approved removal) — удалить или реализовать — проверить: список ≠ surface
- [ ] **O-231** | P2 | S | `maintain_organize` (`src/maintain/organize.rs:176`, 127 строк) — разбить на фазы по образцу `maintain_compress` — проверить: размер
- [ ] **O-232** | P2 | S | `plan_near_merges` (`src/maintain/compress.rs:425`, 120 строк) — вынести scoring — проверить: покрытие тестами
- [ ] **O-233** | P2 | S | `reembed_batches` (`src/maintain/refresh.rs:654`, 130 строк) —разделить batch/budget/publish — проверить: размер
- [ ] **O-234** | P2 | S | Инлайн-тесты >300 строк переносить в соседние `tests.rs` (`refactor/PLAN.md` Stage 3) — проверить: метрика
- [ ] **O-235** | P2 | S | Мёртвый код: удалить алиас-методы (исторически `Storage` trait + Markdown backend 757 строк удалены, `refactor/BACKLOG.md`) — повторный скан остатков — проверить: `dead_code` отчёт
- [ ] **O-236** | P2 | S | Один `ToolSpec`-реестр вместо ручной синхронизации spine/full поверхностей — проверить: несоответствие устранено
- [ ] **O-237** | P2 | S | `crates/rag-store-duckdb/src/db/store.rs` — крупнейший файл; продолжить вынос в `store/*.rs` по concerns — проверить: размер
- [ ] **O-238** | P2 | S | Разделить `Config::from_env` (306 строк, `refactor/BACKLOG.md` §Long functions) на sub-config — проверить: размер
- [ ] **O-239** | P2 | S | `schema::migrate_core` (242 строки) — оставить одной последовательностью, но покрыть таблицей «миграция → проверка» — проверить: чек-лист
- [ ] **O-240** | P2 | S | Каждый крейт — собственный README с контрактом (`rag-code-intel`, `rag-store-duckdb`, `rag-mcp-ui`) — проверить: наличие
- [ ] **O-241** | P2 | S | ADR для каждого решения уровня `ARCHITECTURE_VISION` (`docs/adr/` уже задуман в `refactor/PLAN.md` Stage 0) — проверить: индекс

## 20. Веб-клиент (`web-svelte`: 17 206 строк в `src` — `*.svelte` + `*.ts`, замер 2026-12-05)

- [ ] **O-242** | P1 | S | ESLint (typescript-eslint strict + svelte), Prettier, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `noUnusedLocals` и включение в CI (`REFACTOR_PLAN.md` Phase 1) — проверить: пайплайн
- [ ] **O-243** | P1 | M | Полный пересбор SVG и симуляции на каждое изменение (`docs/REFACTOR_PLAN.md` web findings) — инкрементальный рендер — проверить: fps на 5k узлов
- [ ] **O-244** | P2 | S | Эндпоинты запрашиваются из 2–4 видов с локальными типами — единый store/слой данных — проверить: дедупликацию вызовов
- [ ] **O-245** | P2 | S | Дублирующиеся formatters/debounce/polling — общий `lib/` — проверить: grep повторов
- [ ] **O-246** | P2 | S | Lazy routes и keyed `GraphCanvas` уже заланджены (`refactor/BACKLOG.md` §Clients) — снять оставшиеся eager-импорты — проверить: размер начального бандла
- [ ] **O-247** | P2 | M | Замерить бандл и завести бюджет (число раньше не фиксировалось) — проверить: CI-гейт по kbps
- [ ] **O-248** | P2 | S | Оптимистичные обновления для library/wiki с откатом — проверить: поведение при 503 `STORE_BUSY`
- [ ] **O-249** | P2 | S | Единый обработчик transport-ошибок (исторически «safe transport errors» в native client, веб повторял) — проверить: покрытие
- [ ] **O-250** | P2 | S | Клавиатурная навигация по списку/графу — проверить: ручной прогон
- [ ] **O-251** | P2 | S | ARIA/roles для интерактивных узлов графа — проверить: axe-прогон
- [ ] **O-252** | P2 | M | Компактный режим окна: visual QA на default/compact остаётся незакрытой (`ROADMAP` Final release evidence: «Two-size layout still needs a person») — проверить: скриншоты
- [ ] **O-253** | P2 | S | Виртуализация длинных списков библиотеки — проверить: DOM-узлы на 10k документов
- [ ] **O-254** | P2 | S | Дебаунс поиска с отменой предыдущего запроса (AbortController) — проверить: гонку результатов
- [ ] **O-255** | P2 | S | Кэш ответов поиска в памяти с инвалидацией по ревизии — проверить: повторный ввод
- [ ] **O-256** | P2 | S | Типы ответов генерировать из серверной схемы вместо ручных в `src/api/types.ts` — проверить: диффы с `ToolSpec`
- [ ] **O-257** | P2 | S | Тесты на состояние (loading/empty/error) каждого вида — проверить: число покрытых view
- [ ] **O-258** | P2 | S | Убрать/архивировать легаси `web/` в пользу `web-svelte/` (`improvement-plan.md` §14) — проверить: отсутствие в сборке
- [ ] **O-259** | P2 | S | Diff/restore-представление ревизий с ленивой загрузкой снапшотов (уже lazy на сервере) — проверить: объём данных на экран
- [ ] **O-260** | P2 | S | Прогресс-бар долгих задач (sync/reembed/maintenance) на основе job state — проверить: соответствие стадиям

## 21. egui-клиент (`crates/rag-mcp-ui`)

- [ ] **O-261** | P1 | L | `GraphApp` ~125 полей (`docs/REFACTOR_PLAN.md` egui findings) — разнести по workspace-структурам (Stage 6 уже ввёл per-workspace state) — проверить: число полей
- [ ] **O-262** | P1 | L | `draw_workspace` 799 строк, `draw_project_home` 552, `draw_workspace_toolbar` 533, `drain_worker_events` 478, `draw_canvas` 333 (`refactor/BACKLOG.md` §Long functions) — phased split — проверить: метрику вниз
- [ ] **O-263** | P2 | S | Один и тот же `ViewMode` switch в трёх функциях (`REFACTOR_PLAN.md`) — единый диспатч — проверить: grep
- [ ] **O-264** | P2 | M | Построечный string-keyed lookup для каждого ребра (`REFACTOR_PLAN.md`) — индексировать id → узел — проверить: fps на 10k рёбер
- [ ] **O-265** | P2 | S | HTTP-хелперы скопированы 2–4 раза — общий `GatewayApi` (заланджен частично) — проверить: дедуп
- [ ] **O-266** | P2 | S | `ui/shell.rs:207 paint_route_icon` (130 строк) — табличная маппинг-конфигурация — проверить: размер
- [ ] **O-267** | P2 | S | `ui/detail.rs:41 draw_detail` (120 строк) — разделить секции — проверить: размер
- [ ] **O-268** | P2 | S | `ui/wiki.rs:615 render_wiki_markdown` (113 строки) — вынести рендер-праймер — проверить: размер
- [ ] **O-269** | P2 | S | `ui/operations.rs:146 draw_maintenance` (108 строк) — форма из описания действий — проверить: один источник
- [ ] **O-270** | P2 | S | `app/views/activity.rs:187 body` (109 строк) — компонентизация — проверить: размер
- [ ] **O-271** | P2 | S | Прямой `--db` режим: подтвердить, что он строго read-only Wiki/Connections (`ROADMAP` Native client) — проверить: отказ на записи
- [ ] **O-272** | P2 | S | 30-минутный backup и revision diff/CAS restore уже есть — добавить отображение статуса бэкапа в UI непрерывно — проверить: живой индикатор
- [ ] **O-273** | P2 | S | In-flight мутация не должна инвалидироваться переключением проекта (`ROADMAP` Native client) — regression-тест UI-слоя — проверить: сценарий
- [ ] **O-274** | P2 | S | Snapshot-режим только как топология — явно показать это в UI, чтобы не путать с live — проверить: подпись режима

## 22. Наблюдаемость

- [ ] **O-275** | P1 | M | Единая телеметрия по стадиям запроса (embed → lex → vec → fuse → rerank → pack) — проверить: per-stage p50/p95
- [ ] **O-276** | P1 | S | Метрика возраста FTS и числа dirty-поколений (`improvement-plan.md` §15) — проверить: алерт
- [ ] **O-277** | P2 | S | Доля запросов с пустым результатом, с отсечкой по порогу скора — проверить: дашборд
- [ ] **O-278** | P2 | S | Hit-rate глобального векторного снапшота vs scoped-снапшотов (`ROADMAP` Retrieval: scopes не читают глобальный кэш) — проверить: телеметрия
- [ ] **O-279** | P2 | S | Число обращений к LLM/embedding-провайдеру на запрос и стоимость — проверить: бюджет-метрику
- [ ] **O-280** | P2 | S | `completed_with_errors` уже есть как терминал (`ROADMAP`) — добавить разбивку по типу ошибки — проверить: отчёт
- [ ] **O-281** | P2 | S | Ring-buffer call-log (`src/telemetry.rs`, capacity — процессный глобал, `refactor/BACKLOG.md` §Store) — сделать настраиваемым и экспортируемым — проверить: конфиг
- [ ] **O-282** | P2 | S | RSS/throughput пороги как явные gate-метрики (`ROADMAP` Current release gate) — проверить: alert rule
- [ ] **O-283** | P2 | S | Логи только на stderr (декларация MCP-сервера) — добавить структурированный JSON-режим для сбора — проверить: парсится ли фильтром
- [ ] **O-284** | P2 | S | Корреляция MCP-вызова с HTTP-запросом (trace id) — проверить: сквозной лог
- [ ] **O-285** | P2 | S | Диагностика «почему документ не нашёлся» (не проиндексирован / вне scope / stale FTS / отсечён скором) — проверить: объяснимость
- [ ] **O-286** | P2 | S | `list_recent_ops` как основной источник статуса долгих операций (уже обходной путь на curl-таймаут 900 s, `OPTIMISATION_AUDIT` Point 3 caveat) — добавить ETA — проверить: наблюдение без HTTP-кода
- [ ] **O-287** | P2 | S | Health: покрытие всех подсистем (lane, FTS, vector identity, watcher) одним aggregate-запросом (уже начато в status layer, `ROADMAP`) — проверить: число запросов
- [ ] **O-288** | P2 | S | Счётчик отказов `STORE_BUSY` по типам работ — проверить: тренд

## 23. Безопасность

- [x] **O-289** | P0 | S | **Закрыто незакоммиченной работой (проверено 2026-12-05):** все пять `/v1/code/{map,source,impact,path,changes}` стоят в read-allowlist (`src/http_api/auth.rs:250-254`) и покрыты тестом (`src/http_api/auth.rs:1165-1169`). Держать `[x]` только после коммита этого дерева (O-481) — иначе закрытие относится к рабочему состоянию, а не к HEAD
- [x] **O-290** | P0 | S | **Закрыто кодом (проверено 2026-12-05):** `check_url` валидирует схему (только http/https, `src/web_ingest.rs:255,263`) и хост (`src/web_ingest.rs:85-143` отсекает loopback, private, link-local — то же закрывает metadata-адрес 169.254.x), редирект перепроверяется `check_final_url` (`src/ingest.rs:265+`), вызовы с `ingest_url_allow` покрыты тестами (`src/web_ingest.rs:394`, `src/ingest/tests.rs:33`). Открытый остаток: явный негативный тест именно на облачный metadata-endpoint
- [ ] **O-291** | P1 | S | Allowlist ингеста `RAG_INGEST_ROOTS` уже требуется (декларация MCP) — проверить разрешение канонического пути после allowlist (commit `c0115a5`) на новых путях — проверить: symlink-тест
- [ ] **O-292** | P1 | S | HTTPS обязателен для удалённого `RAG_PRIMARY_URL` (сделано, `0080aac` A-30) — распространить на embedding/LLM/rerank base URLs — проверить: конфиг-валидация
- [ ] **O-293** | P1 | M | Prompt-injection: текст источника — данные, не команды; добавить явный фильтр инструкций в wiki-compile и judge — проверить: adversarial fixture
- [ ] **O-294** | P2 | S | Секреты: `list_secrets`/`delete_secret`-подобный аудит для env-передач в логах — проверить: grep утечек
- [ ] **O-295** | P2 | S | Размер тела запроса 1 MiB (`ROADMAP` Product API) — проверить на multipart/upload путях отдельно — проверить: 413
- [ ] **O-296** | P2 | S | SQL-инъекция: все user-значения через параметры; `in_placeholders` helper (O-161) закрывает склейку — проверить: статический скан
- [ ] **O-297** | P2 | S | Ограничение zip/архивных форматов (zip bomb) в ингесте — проверить: crafted archive
- [ ] **O-298** | P2 | S | Rate limiting по IP/токену для публичного bind (по умолчанию localhost, но `RAG_HTTP_BIND` возможен) — проверить: стресс
- [ ] **O-299** | P2 | S | Аудит-лог админ-мутаций (удаление, restore, apply_maintenance) с актором — проверить: запись
- [ ] **O-300** | P2 | S | `shell_commands` в gate (`crates/rag-code-intel/src/gate.rs:145`) — подтвердить отсутствие исполнения при запросе — проверить: sandbox-тест
- [ ] **O-301** | P2 | S | Депендентность: `rmcp 1.4.0` с RUSTSEC-2026-0462 игнорируется в `deny.toml`, т.к. клиентские транспорты не компилируются (`refactor/BACKLOG.md` §Dependencies) — добавить CI-гейт на включение client-фичи — проверить: падение при feature
- [ ] **O-302** | P2 | S | `chrono` unmaintained notice проигнорирован (commit `8f50cd4`) — завести срок пересмотра — проверить: запись в deny.toml
- [ ] **O-303** | P2 | S | Права на `task_session` как metadata, не credential (`docs/code-intelligence/ANALYSIS_TASKS.md`) — явно отразить в доках и ответах — проверить: текст
- [ ] **O-304** | P2 | S | Redaction путей и токенов в операционном Activity (`ROADMAP`: sanitized metadata only) — проверить: выборку логов
- [ ] **O-305** | P2 | S | Ограничение длины/вложенности JSON на входных телах (защита от stack-depth) — проверить: crafted payload

## 24. Тестирование и качество

- [ ] **O-306** | P1 | M | `testkit` за feature-флагом и удаление 8 копий `open_temp_store` + 15 `test_config` (`REFACTOR_PLAN.md` Phase 1) — проверить: grep копий
- [ ] **O-307** | P1 | M | Паритивные тесты MCP vs HTTP расширить на search/pack_context/multi_get/wiki write/get_neighbors (исторически 16 дрейфов в `tests/it/parity_test.rs`) — проверить: покрытие всех пар
- [ ] **O-308** | P1 | S | Убрать env-зависимость тестов: nanosec vs microsec сравнение, 5 s бюджет дочерних процессов при `RUST_BACKTRACE=1`, 2 s семафоры (`REFACTOR_PLAN.md` 0.10) — проверить: прогоны с разным env
- [ ] **O-309** | P2 | M | Property-тесты для chunking/rename/graph-resolve — проверить: число контрпримеров
- [ ] **O-310** | P2 | M | fuzz-цели для ингеста (OOXML/PDF-пути) и парсеров манифестов — проверить: corpus в `tests/fixtures`
- [ ] **O-311** | P2 | M | Golden-корпус для каждого формата документа (docx/xlsx/md/html/pdf) с ожидаемым текстом — проверить: дифф
- [ ] **O-312** | P1 | S | Запуск Rust-тестов на Linux в CI (`REFACTOR_PLAN.md` Phase 1) — проверить: матрица
- [ ] **O-313** | P2 | S | Тайминг-тесты у холодного/тёплого векторного снапшота и hybrid p95 (обещаны в `refactor/PLAN.md` Stage 0 baseline) — проверить: наличие в `db/search/tests.rs`
- [ ] **O-314** | P2 | M | Регрессия качества retrieval как CI-гейт (минимальный recall@k на labeled set, уже есть A-18 hybrid gate, `8f50cd4`/`bd34685`) — расширить на rerank-on/off — проверить: ворота
- [ ] **O-315** | P2 | S | Тесты на crash-consistency (dirty FTS, прерванная мутация) — уже заявлены в `ROADMAP` — проверить: воспроизведение
- [ ] **O-316** | P2 | S | Тесты на CAS-гонку prepare/commit (политика `ROADMAP` Ingest) — проверить: детерминированную гонку
- [ ] **O-317** | P2 | S | Тест coverage-гейта после S-03: stale/missing coverage → fallback — проверить: MCP-сценарий
- [ ] **O-318** | P2 | S | Интеграционный тест recovery import на rejection id/URI cross-collision (обещано в `ROADMAP`) — проверить: rollback всех items
- [ ] **O-319** | P2 | S | Тест retention bounded (police prune не считает size/permission failures удалением) — проверить: фикстуру
- [ ] **O-320** | P2 | S | Визуальный regression harness (скриншоты Home/Library/Search/Wiki/Connections/Operations) — отложен как evidence-gated (`ROADMAP`) — открыть при втором таргете — проверить: детерминизм
- [ ] **O-321** | P2 | S | Тесты Python-скриптов в CI (частично сделано, `dc81ad5` A-29) — покрыть новые `qualify_*`/`smoke_*` — проверить: список
- [ ] **O-322** | P2 | S | Мутационное тестирование критичных модулей (dedupe, rename, cfg-filter) — проверить: mutation score
- [ ] **O-323** | P2 | S | Заморозить время в тестах (`time` util) вместо wall-clock — проверить: flakiness-трек

## 25. Eval и измерение качества

- [ ] **O-324** | P1 | M | RAGAS-адаптер/экспорт в RAG triad (faithfulness, answer relevancy, context precision/recall) — в коде не найден (`ragas`: 0 совпадений в `src`/`crates`), только поле `faithfulness` в `src/bin/eval.rs:547` (`improvement-plan.md` §8) — проверить: совместимый JSON
- [ ] **O-325** | P1 | M | Метрики context precision/recall формально не отделены от recall@k — добавить — проверить: отчёт eval
- [ ] **O-326** | P2 | S | `evaluate_compare` (`src/bin/eval.rs:710`, 129 строк) — вынести статистику (дельта, CI) и добавить доверительный интервал — проверить: bootstrap
- [ ] **O-327** | P2 | S | Статистическая значимость A/B обязательна перед включением фичи (`improvement-plan.md`: «не включать по умолчанию без выигрыша») — проверить: гейт
- [ ] **O-328** | P1 | M | Eval-корпус retrieval (hybrid gate на замороженной фикстуре, `bd34685` A-18) расширить до нескольких доменов (код/проза/таймлайн) — проверить: отдельные метрики
- [ ] **O-329** | P2 | S | Judge-промпт версионировать и включать version в артефакт eval — проверить: воспроизводимость
- [ ] **O-330** | P2 | S | Кэш judge-оценок по (answer_hash, context_hash, prompt_version) — проверить: стоимость прогона
- [ ] **O-331** | P2 | S | Ручная разметка сабсет-подтверждение (human spot-check) для judge-дрейфа — проверить: согласие
- [ ] **O-332** | P2 | S | Регрессия латентности как часть eval-прогона (качество + скорость вместе) — проверить: один артефакт
- [ ] **O-333** | P2 | S | Метрика «доля ответов с цитатой, покрывающей утверждение» — проверить: judge-критерий
- [ ] **O-334** | P2 | S | Отчёт по классам запросов (code / factual / temporal / global) — проверить: сегментные метрики. **Измерено 2026-12-05:** aggregate-гейт CI (0.9 / 0.75) проходит при recall@5 0.9583 / MRR 0.8153, но внутри него класс «EN-запрос по RU-эталону» = recall 0.0 (`remote-auth-en`), и ещё 5 запросов с rr ≤ 0.5 — сегментный отчёт и есть способ увидеть то, что скрывает aggregate (таблица в конце §25)
- [ ] **O-335** | P2 | S | Публикация eval-артефактов в `docs/qualification/` по существующему шаблону — проверить: индекс
- [ ] **O-336** | P2 | S | Eval для wiki-compile (полнота/непротиворечивость компиляции) — сейчас eval сфокусирован на retrieval — проверить: отдельный набор
- [ ] **O-337** | P2 | S | Eval графа: точность рёбер vs manually labelled выборка — проверить: матрицу
- [ ] **O-338** | P2 | S | Eval дедупликации: доля ложных слияний — проверить: выборку
- [ ] **O-339** | P2 | S | Долгосрочный тренд метрик (временной ряд) вместо точечных прогонов — проверить: историю

### Измеренные промахи ранжирования (`repository-v1`, lex, 2026-12-05)

Прогон той же команды, что стоит в CI (`.github/workflows/checks.yml:44-48`), с выводом в `/tmp`, чтобы не
пачкать дерево:

```bash
nice -n 10 cargo +stable run --locked --bin eval \
  --dataset data/eval/repository-v1.json \
  --modes lex --warmup 1 --repeat 3 \
  --min-recall-at-k 0.9 --min-mrr 0.75 --json > /tmp/eval-repository.json
```

Прогон завершился exit 0: корпус 16 документов / 141 чанк, 24 запроса × 1 прогрев × 3 повтора,
**aggregate recall@5 0.9583, MRR 0.8153** (гейт 0.9 / 0.75 пройден).

| Запрос | Эталон | rank-1 | RR | recall@5 |
|---|---|---|---:|---:|
| `remote-auth-en` | `AUTHENTICATION.md` | `DATABASE_SYNC.md` | 0.00 | **0.00** |
| `mcp-connect` | `CONNECT.md` | `README.md` | 0.20 | 1.00 |
| `snapshot-before-generation` | `KNOWLEDGE_REVIEW.md` | `review.rs` | 0.20 | 1.00 |
| `ann-gate` | `ROADMAP.md` | `ARCHITECTURE_VISION.md` | 0.33 | 1.00 |
| `llm-wiki` | `LOCAL_LLM_WIKI.md` | `README.md` | 0.33 | 1.00 |
| `pdf-extract` | `file_ingest.rs` | `README.md` | 0.50 | 1.00 |

Шесть запросов из 24 ранжируются мимо эталона. Проверено, что все эталоны лежат в `corpus` датасета (16 путей,
все существуют), поэтому это промахи ранжирования, а не разметки. Единственный нулевой recall — кросс-лингвальный
кейс, см. **O-179**. Гибридная фикстура (`data/eval/hybrid-fixture-v1.json`, 10 документов / 10 чанков, mock-эмбеддер):
recall 1.0, MRR 1.0, vector/hybrid **p95 6.40 ms** против целевых 300 ms, **1050.78 qps**, RSS 16.08 MiB,
`scale_recommendation.path = "full_scan"`, `failed_thresholds: []` — этот прогон не создаёт основания для ANN,
масштабные цифры живут в `docs/RETRIEVAL_EVALUATION.md:200-210` (см. **O-049**, **O-401**). См. также **O-510** в §39
про устаревшие `dataset_content_hash` в закоммиченных A/B-артефактах.

## 26. Операции, задачи и обслуживание

- [ ] **O-340** | P1 | M | Watcher есть (`src/watch.rs`, 620 строк) — добавить debounce-настройку и метрику лага source→index — проверить: время до появления в поиске
- [ ] **O-341** | P1 | S | Исключить generated caches/build output и venv — уже в политике (`ROADMAP` Ingest) — добавить отчёт «сколько исключено и почему» — проверить: diagnostics
- [ ] **O-342** | P2 | S | `wiki-refresh.sh` под launchd: проблема TCC на `~/Documents` решена переносом состояния (`docs/OPTIMISATION_AUDIT_20261002.md` Point 1) — добавить self-check правок при смене пути — проверить: dry-run
- [ ] **O-343** | P2 | S | Квота `RAG_MAINT_MAX_DOCS` и кап `max_docs`: обещанная очистка стабов не происходила при capped-прогоне (`OPTIMISATION_AUDIT` Point 3) — явно сообщать в ответе, что зачистка пропущена — проверить: поле в отчёте
- [ ] **O-344** | P2 | S | Таймаут MCP-вызова 900 s меньше долгих rebuild-операций (`OPTIMISATION_AUDIT` Point 3 caveat) — все долгие операции делать job-ассинхронными — проверить: отсутствие client-таймаута
- [ ] **O-345** | P1 | M | Приостановка/возобновление maintenance на живой ноде (checkpoint) — проверить: возобновление без потери
- [ ] **O-346** | P2 | S | Retention задач и ops-log уже bounded (`ROADMAP`) — добавить политику по возрасту, а не только по числу — проверить: конфиг
- [ ] **O-347** | P2 | S | Backup: 30-минутный цикл и verified publication есть — добавить ротацию по размеру/диску — проверить: free-space гейт
- [ ] **O-348** | P2 | S | `doctor`/`doctor_repair`: guarded corpus-scale repair есть — добавить план-превью с оценкой времени — проверить: dry-run
- [ ] **O-349** | P2 | S | Единый «runbook» режим: одна команда диагностики состояния корпуса/индексов/_lane_ — проверить: вывод
- [ ] **O-350** | P2 | S | Кэширование expensive diagnostics (чтобы `status` не строил всё заново) — проверить: латентность status
- [ ] **O-351** | P2 | S | Приоритет jobs: интерактивные операции важнее фоновых в одной lane — проверить: вытеснение
- [ ] **O-352** | P2 | S | Наблюдаемость очереди ожидания write-lane (сколько запросов встало в очередь) — проверить: метрику
- [ ] **O-353** | P2 | S | Graceful degradation при переполнении диска (не падать, а refuse writes явно) — проверить: fill тест
- [ ] **O-354** | P2 | S | Автоматическая очистка устаревших wiki-страниц (policy, а не вручную) — проверить: план

## 27. Портируемость и восстановление

- [ ] **O-355** | P1 | M | Кросс-нодовая репликация control-записей (tasks/notes) не квалифицирована (`docs/code-intelligence/ANALYSIS_TASKS.md`) — проверить: синхронизацию на второй ноде
- [ ] **O-356** | P2 | S | Портативные бандли имеют капы 64 MiB / 10 000 документов / 50 000 чанков (`ROADMAP`) — добавить стриминговый/частичный экспорт сверх капа — проверить: большой корпус
- [ ] **O-357** | P2 | S | `prepare_recovery_bundle_for_import` (`src/mcp/recovery.rs:257`) — отчёт коллизий до удаления (сейчас rollback всего) — проверить: частичный импорт по флагу
- [ ] **O-358** | P2 | S | Восстановление после обрыва импорта: идемпотентный повтор — проверить: двойной запуск
- [ ] **O-359** | P2 | S | Экспорт/импорт графа и kg-фактов как часть bundle (сейчас bundle документный) — проверить: полноту
- [ ] **O-360** | P2 | S | Проверка бэкапа повторным открытием есть (`BACKLOG_500` 32) — добавить восстановление-на-место (restore drill) в CI как smoke — проверить: регулярный прогон
- [ ] **O-361** | P2 | S | Версионирование формата бандла с миграцией между vN — проверить: чтение старого
- [ ] **O-362** | P2 | S | Схема-миграция: даунгрейд-путь или явный отказ — проверить: тест
- [ ] **O-363** | P2 | S | Vault export: полнота (wiki + graph + revisions) — проверить: сравнение с БД
- [ ] **O-364** | P2 | S | Проверка SHA-256 сайдкара автоматическая при старте из бэкапа — проверить: отказ при рассогласовании
- [ ] **O-365** | P2 | M | Markdown как активный source of truth — отложено (`ROADMAP` V-O6, `refactor/BACKLOG.md`: Storage trait удалён) — возвращать только по entry-условию — проверить: conformance-набор

## 28. Сборка, CI и зависимости

- [ ] **O-366** | P1 | L | Миграция `rmcp 1.4.0 → 3.x` (RUSTSEC-2026-0462, pin из-за соответствия macro/runtime) —Затрагивает каждый `#[tool]`-роутер, `mcp::http` и фасад (`docs/refactor/BACKLOG.md` §Dependencies) — проверить: паритив wire-shape
- [ ] **O-367** | P1 | M | Разбить длительность CI: параллельные job-ы по крейтам вместо одного workspace-прогона (замер: `cargo check --workspace` > 600 s) — проверить: wall time
- [ ] **O-368** | P2 | S | Кэш сборки для DuckDB-зависимости (`refactor/PLAN.md` Phase 1) — проверить: warm build
- [ ] **O-369** | P2 | S | `[workspace.dependencies]` (`REFACTOR_PLAN.md` Phase 1) — проверить: отсутствие версий в крейтах
- [ ] **O-370** | P2 | S | CI-гейт на `cargo deny` с объяснением каждого ignore (сейчас chrono, rmcp) — проверить: отчёт
- [ ] **O-371** | P2 | S | Дедупликация профилей: `opt-level=1` для deps в dev/test — проверить: размер/скорость
- [ ] **O-372** | P2 | S | Пины actions по commit SHA уже сделаны (`dc81ad5` A-29) — добавить проверку свежести пина раз в квартал — проверить: задачу
- [ ] **O-373** | P2 | S | Бинарь: измерить размер и завести бюджет (`refactor/PLAN.md` Stage 0 baseline) — проверить: артефакт CI
- [ ] **O-374** | P2 | S | Feature-матрица (spine/full, tokenizers, legacy-duckdb) — документировать и тестировать каждую комбинацию в CI — проверить: матрицу
- [ ] **O-375** | P2 | S | Сборка без C++ (default на `lin`) — проверить, что CI не собирает DuckDB заново (`refactor/BACKLOG.md` §Dependencies) — проверить: логи
- [ ] **O-376** | P2 | S | Линтер/format гейт `scripts/check-fmt-changed.sh` — расширить на фронтенд — проверить: пайплайн
- [ ] **O-377** | P2 | S | Артефакты квалификации (hashes, reports) — не хранить в git; использовать ignored cache (`CODE_INTELLIGENCE_PLAN` упоминает private artifact cache) — проверить: `.gitignore`. **Частично закрыто (2026-12-05):** корневые артефакты eval-гейтов добавлены в `.gitignore:34-40` (`/eval-example.json`, `/eval-repository.json`, `/eval-hybrid-fixture.json`); eval бинарь не имеет флага вывода отчёта (только `--compare-out`/`--triad-out`), поэтому локальный прогон ворот неизбежно пачкает дерево. Проверено: `cargo +stable run --locked --bin eval -- --modes lex --min-recall-at-k 0.5 --min-mrr 0.5 --json > eval-example.json` → exit 0, 3218 байт, `git status --porcelain` файл не показывает, `git check-ignore -v` отдаёт правила 38-40. Остаток: квалификационные хэши/отчёты — часть артефактов (`data/eval/*.baseline.json`, `docs/qualification/**`) закоммичена намеренно как evidence, их перенос в ignored cache требует решения
- [ ] **O-378** | P2 | S | Замерить время полного тестового прогона и разбить медленные тесты — проверить: top-N slow

## 29. Конфигурация и переменные окружения

- [ ] **O-379** | P1 | S | 3 env-чтения вне `Config::from_env` (`docs/refactor/BACKLOG.md` §Store): `RAG_EMBED_CONCURRENCY` (`src/embeddings/mod.rs:197`), `RAG_TOKENIZER_JSON` (`crates/rag-store-duckdb/src/search_pack.rs:104`), `RAG_WORKER_THREADS` (`src/ops.rs:599`, читается до рантайма и `Config`, и повторно в `src/http_api/resources.rs:37`) — свести в `StoreOptions`/`Config` — проверить: grep. Было 5 чтений: `RAG_DB_THREADS`/`RAG_DB_MEMORY_LIMIT` удалены как inert (O-507, 2026-12-05)
- [ ] **O-380** | P2 | S | `src/http_api/resources.rs` повторно читает три переменных для ресурс-отчёта (там же) — читать из конфига — проверить: один источник
- [ ] **O-381** | P2 | S | 81 поле `Config` сгруппировать по под-конфигам (retrieval / ingest / llm / ops / security) — проверить: flat-структуру убрать
- [ ] **O-382** | P2 | S | Машиночитаемый `config dump` с эффективными значениями и источниками (env/default) — проверить: вывод
- [ ] **O-383** | P2 | S | Валидация конфигов на старте с полезным сообщением (сейчас часть падает поздно) — проверить: negative тест
- [ ] **O-384** | P2 | S | Запрет противоречивых комбинаций (например, `rerank=true` без провайдера) явным образом — проверить: ошибку
- [ ] **O-385** | P2 | S | Документированный список всех `RAG_*` переменных с дефолтами — проверить: автогенерацию из кода
- [ ] **O-386** | P2 | S | Горячая перезагрузка части конфигов (пороги, лимиты) без рестарта — проверить: сценарий
- [ ] **O-387** | P2 | S | Профили окружения (dev / local / prod) одним флагом — проверить: переключение
- [ ] **O-388** | P2 | S | Проверка, что секреты не попадают в `config dump`/логи — проверить: redaction тест

См. также **O-507** в §39: `RAG_DB_THREADS` и `RAG_DB_MEMORY_LIMIT` читались только в ресурс-отчёте; закрыто 2026-12-05 удалением inert-ручек.

## 30. Продуктовые и UX-разрывы (не код-качество)

- [ ] **O-389** | P1 | S | Объяснимость ранжирования в UI: почему этот чанк на первом месте (legs, скоры, boosts) — проверить: экран
- [ ] **O-390** | P1 | M | Управление корпусом: массовые операции (retag, move wing, archive) из UI — проверить: сценарий
- [ ] **O-391** | P2 | S | Сохранённые поиски/дэшборды над собственным корпусом — проверить: CRUD
- [ ] **O-392** | P2 | S | Уведомление о том, что индекс устарел (FTS/vector), прямо в результатах поиска — проверить: баннер
- [ ] **O-393** | P2 | S | Экспорт результатов поиска (CSV/Markdown) для отчётов — проверить: файл
- [ ] **O-394** | P2 | S | Разделение личного/командного корпуса (wing-policy) в UI — проверить: фильтры
- [ ] **O-395** | P2 | S | Быстрая навигация «открыть источник» из чанка к точной строке — проверить: переход
- [ ] **O-396** | P2 | S | История запросов и повтор из UI (с телеметрией запроса) — проверить: список
- [ ] **O-397** | P2 | S | Шаблоны промптов для compile/judge, редактируемые пользователем — проверить: сохранение
- [ ] **O-398** | P2 | S | Уведомление о завершении долгой задачи (desktop notification/webhook) — проверить: сигнал
- [ ] **O-399** | P2 | S | Права на чтение отдельных wing (гранулярный доступ) — сейчас роли грубые — проверить: матрицу
- [ ] **O-400** | P2 | S | Onboarding-поток: первый ingest → первый осмысленный ответ за N шагов — проверить: прогон

## 31. Большие ставки (только по данным)

- [ ] **O-401** | P3 | L | Native ANN/VSS — gate: два representative release-прогона выше 300 ms vector/hybrid p95 (`ROADMAP` evidence-gated). Текущий замер 133.98 ms на 100 111 чанках — гейт **не пройден**, работа не запланирована — проверить: бенчмарк. **Проверено 2026-12-05:** fresh-прогон CI-фикстуры (hybrid, mock-эмбеддер) дал p95 6.40 ms при 1050.78 qps и RSS 16.08 MiB, `scale_recommendation = full_scan`, `failed_thresholds: []`; на 10 документах это не representative release-прогон, поэтому гейт по-прежнему не пройден и опирается на таблицу `docs/RETRIEVAL_EVALUATION.md:200-210` (воспроизводится `scripts/bench_real_index.py`, пороги — флагами `--max-p95-ms`/`--max-rss-mib`/`--min-throughput-qps`). В доках прямо сказано, что RSS/throughput для тех двух замеров не записаны
- [ ] **O-402** | P3 | L | HNSW-реализация (`hnsw_rs` или DuckDB VSS при persistence-safe) — внутри O-401, не раньше — проверить: recall parity
- [ ] **O-403** | P3 | M | Семантический кэш ответов (GPTCache-style) — актуально только при дорогой compile/judge (`improvement-plan.md` §12; в коде 0 совпадений) — проверить: hit-rate/стоимость
- [ ] **O-404** | P3 | L | Мультимодальность: OCR/аудио через внешний конвертер (`improvement-plan.md` §11) — проверить: качество на выборке
- [ ] **O-405** | P3 | L | GraphRAG NER + community summaries (`improvement-plan.md` §10) — при реальном глобальном вопросе — проверить: сравнение с hybrid
- [ ] **O-406** | P3 | M | Гибридный temporal reasoning (интервалы как фильтр и как скор) — проверить: time-eval
- [ ] **O-407** | P3 | M | Автоматическое обновление корпуса по событию (webhook из хранилища) — проверить: задержку
- [ ] **O-408** | P3 | M | Кросс-модальное ранжирование (код ↔ документация в одном ответе) — проверить: смешанный датасет
- [ ] **O-409** | P3 | M | Модельная маршрутизация: дешёвая модель для filter, дорогая для synthesis — проверить: стоимость/качество
- [ ] **O-410** | P3 | L | Federated поиск по нескольким нодам без общего писателя (non-goal: multi-master — `ROADMAP`) — только как read-only federation — проверить: консистентность
- [ ] **O-411** | P3 | M | Active learning: разметка самых спорных пар по judge-неопределённости — проверить: рост метрик на метку
- [ ] **O-412** | P3 | S | A/B фичи-флаг фреймворк вместо ручного сравнения — проверить: инфраструктуру

## 32. Производительность: вторичные горячие точки

- [ ] **O-413** | P1 | M | `reference/call` кэш resolution уже версионирован и content-addressed (`INCREMENTAL_RESOLUTION.md`) — расширить на другие graph families (сейчас «Other graph families continue recomputation») — проверить: warm-время
- [ ] **O-414** | P2 | S | Bulk-чтение AST-кэша сохраняет неизменные payload (`resolution_cache.rs`) — добавить метрику доли переиспользования — проверить: telemetry
- [ ] **O-415** | P1 | M | Signature/manifest изменения по-прежнему пересчитывают все call sites (synthetic benchmark: 288 app call sites, `qualification/incremental-resolution-2026-10-26`) — сузить область инвалидации — проверить: тот же workload
- [ ] **O-416** | P2 | S | Пустые-reference документы считать отдельно (уже отдельный счётчик, `INCREMENTAL_RESOLUTION.md`) — использовать для пропуска работы — проверить: время
- [ ] **O-417** | P2 | M | `force_full_resolution` как регулярный аудит в CI (не только вручную) — проверить: эквивалентность
- [ ] **O-418** | P2 | S | Memory: замерить RSS индекса на representative корпусе и завести gate (`ROADMAP` gate упоминает RSS, но число не зафиксировано) — проверить: baseline
- [ ] **O-419** | P2 | S | Пул соединений/воркеров DuckDB: подтвердить, что долгий `DuckDB copy` не держит Store mutex (обещание `ROADMAP` Recovery) — проверить: конкурентный запрос во время бэкапа
- [ ] **O-420** | P2 | S | Snapshot-построение для project/document/source scope через SQL-materialized transient snapshots — кешировать переиспользуемые префиксы — проверить: время второго запроса
- [ ] **O-421** | P2 | S | URI lookup indexes — добавить метрику selectivity (чтобы не деградировали при росте) — проверить: план
- [ ] **O-422** | P2 | S | Строковые сравнения вместо временных объектов (`c0115a5` стиль) — продолжить по горячим путям — проверить: профиль

## 33. Данные, схема и целостность

- [ ] **O-423** | P1 | M | Ревизии: raw-документы защищены от restore (403 source-controlled, `ROADMAP` evidence) — добавить явный UI-текст причины — проверить: сообщение
- [ ] **O-424** | P2 | S | `source_manifest` выживает при rebind родительского/дочернего root (`ROADMAP` Ingest) — добавить тест на глубокие переименования — проверить: regression
- [ ] **O-425** | P2 | S | Точные legacy-дубли: cleanup конвергирует детерминированными батчами и пропускает ambiguous/protected — добавить отчёт «почему пропущено» — проверить: объяснение
- [ ] **O-426** | P2 | S | Oversized files: репорт уже есть — добавить в него рекомендацию по чанкингу — проверить: вывод
- [ ] **O-427** | P2 | M | Целостность: `check_duplicate` и `cleanup_source_duplicates` не покрывают near-dup (только exact) — расширить с явной политикой keeper — проверить: выборку
- [ ] **O-428** | P2 | S | Контент-хэш (blake3) как идентичность, UUID как id (`ROADMAP` V-O8) — проверить отсутствие смешения — проверить: схему
- [ ] **O-429** | P2 | S | Статусы/layer документные: добавить инвариант-тест «нет документов вне известных статусов» — проверить: CI
- [ ] **O-430** | P2 | S | Счётчики корпуса (`stats`) должны сходиться с SELECT-проверкой — добавить self-audit — проверить: расхождение

## 34. Интеграции и экосистема

- [ ] **O-431** | P1 | S | Подключить существующий `ingest_url` к внешнему конвертеру (markitdown/Docling) как опциональный subprocess по образцу Poppler (`improvement-plan.md` §2) — проверить: структуру PDF/DOCX
- [ ] **O-432** | P2 | S | Интеграция с git-хуком: индексирование на post-commit локально — проверить: сценарий
- [ ] **O-433** | P2 | S | Экспорт в Obsidian/Markdown vault (уже есть `export_vault`) — добавить обратный импорт без потери ссылок — проверить: round-trip
- [ ] **O-434** | P2 | S | Поддержка внешнего векторного индекса только как read-through кэш (remote DB как SoT — non-goal, `ROADMAP`) — проверить: отсутствие записи наружу
- [ ] **O-435** | P2 | S | LLM-провайдеры: единый интерфейс retries/backoff для embeddings, rerank, judge (сейчас логика повторена) — проверить: общую реализацию
- [ ] **O-436** | P2 | S | OpenAI-compatible rerank: поддержать нативный `/rerank` endpoint (jina/cohere-подобный) вместо chat-эмуляции — проверить: провайдер
- [ ] **O-437** | P2 | S | MCP `_meta` propagation: уже используется `rag/task_session` (`ANALYSIS_TASKS.md`) — добавить trace id в тот же канал — проверить: сквозной трек
- [ ] **O-438** | P2 | S | SDK/клиенты: сгенерированный TypeScript-клиент из `ToolSpec` — проверить: артефакт
- [ ] **O-439** | P2 | S | Интеграция с CI: гейт «качество retrieval не упало» (`O-314`) как отдельный step — проверить: pipeline
- [ ] **O-440** | P2 | S | Импорт из Notion/Confluence через внешний конвертер — проверить: структуру/вложенность

## 35. Документация и DX

- [x] **O-441** | P1 | S | ~~Пометить `docs/BACKLOG_500.md` как superseded (пункты 101–500 — шаблон без привязки к коду) со ссылкой на этот план~~ **Закрыто (`c9c41ee`, проверено 2026-12-06):** шапка `docs/BACKLOG_500.md` несёт «Superseded 2026-12-05 by OPTIMIZATION_PLAN_20261205.md» с разбором шаблона 101–500; `docs/ROADMAP.md` ссылается на этот план как на замену открытой части BACKLOG_500
- [x] **O-442** | P1 | S | ~~Обновить `improvement-plan.md`: §1–§5 и §6 уже реализованы (см. таблицу «0.») — иначе все, кто читает, тратят время на призрачные P0~~ **Закрыто (`c9c41ee`, проверено 2026-12-06):** шапка «Статус на 2026-12-05» разбирает каждую строку §1–§7 (сделано/частично/открыто со ссылками на O-пункты) и объявляет документ историческим; актуальный список — этот план
- [ ] **O-443** | P2 | S | `docs/REFACTOR_PLAN.md` уже объявлен superseded — проследовать примеру и добавить «verified against» дату в каждый исторический документ — проверить: заголовок
- [ ] **O-444** | P2 | S | Контрактные документы для каждой новой фичи (`refactor/PLAN.md` Stage 0 + сложившаяся практика `docs/code-intelligence/*.md`) — сделать обязательным пунктом PR — проверить: чек-лист
- [ ] **O-445** | P2 | S | Примеры использования каждого MCP-инструмента (по образцу JSON-фрагментов в `ANALYSIS_TASKS.md`) — проверить: покрытие
- [ ] **O-446** | P2 | S | Руководство по миграции embedding-модели (сейчас это самая операционно тяжёлая процедура) — проверить: пошаговый прогон
- [ ] **O-447** | P2 | S | Диспетчер задач/воркфлоу для агентов: описать spine-каскад (`query_with_index → search_wiki → search → get_neighbors → get_document → pack_context`) как обязательный путь в доках клиента — проверить: наличие
- [ ] **O-448** | P2 | S | Запретить в доках ссылки на «уже не существующие» функции (`wiki::put_wiki_page`, `Storage::upsert_document`) — проверить: скан
- [ ] **O-449** | P2 | S | Карту репозитория (`repo_map.rs`) — синхронизировать с фактической структурой после Stage 3 — проверить: автогенерацию
- [ ] **O-450** | P2 | S | CHANGELOG для клиент-видимых изменений (практика уже есть: `88e15cd` docs(changes)) — автоматизировать из commit trailer — проверить: сборку
- [ ] **O-451** | P2 | S | Onboarding-док для контрибьютора: как добавить MCP-инструмент (одна таблица `ToolSpec`, use case, parity-тест) — проверить: повторимость
- [ ] **O-452** | P2 | S | Документировать границы non-goals с причиной (`ROADMAP` Non-goals) в виде ADR — проверить: ссылки
- [ ] **O-453** | P2 | S | Пример «самая частая ошибка»: пустой результат из-за stale FTS/вне scope — с диагностика-командой — проверить: раздел
- [ ] **O-454** | P2 | S | Документировать таймаут-бюджеты (900 s MCP, 1 MiB тело, 30 s тесты) в одном месте — проверить: список

## 36. Надёжность и отказы

- [x] **O-455** | P0 | M | ~~Provider failure atomicity на границе ingest-батча~~ **Закрыто (2026-12-05, тестом параллельной сессии; в `main` с 2026-12-06, `67ba0e8`):** `src/ingest/tests.rs:751 async fn provider_failure_mid_batch_leaves_no_partial_document_state` — батч из трёх `ingest_many`, у среднего отказа провайдера (`FailOnMarkerEmbedder:734`); проверено, что средний падает один (`:781`), а соседние документируются; затем `find_by_uri` → `None` (`:791-797`), `find_node_by_uri` → `None` (`:799-805`), `list_documents()` ровно 2 и ни в одном теле нет маркера (`:806-815`). Отдельной pending-таблицы у ingest-пути нет (`pending` только у reembed/sync-outbox: `crates/rag-store-duckdb/src/db/repos.rs:690,1153`), так что проверка состояния БД полная. Остаток (не блокер): явного `list_chunks_for_document` на ноль для отказавшего члена нет — проверено только отсутствие документа и узла. Проверка: `cargo +stable test --workspace --locked` → 1881 passed / 0 failed / 4 ignored, exit 0 (2026-12-05, рабочее дерево). Автор правки — параллельная сессия; тест закоммичен в `main` как `67ba0e8`.
- [ ] **O-456** | P1 | M | Cancellation: queued — немедленная, running — cooperative (`ROADMAP`) — покрытие всех долгих операций, не только sync — проверить: каждую job-тип
- [ ] **O-457** | P1 | S | Recovery после падения процесса в середине мутации: dirty path сохраняет single-flight repair (`ROADMAP`) — добавить стресс-тест kill -9 — проверить: консистентность
- [ ] **O-458** | P2 | M | Circuit breaker для LLM/embedding/rerank провайдеров (деградация вместо лавины таймаутов) — проверить: поведение при 5xx
- [ ] **O-459** | P2 | S | Бюджеты времени на каждую стадию запроса с частичным ответом (не отдавать всё или ничего) — проверить: timeout-путь
- [ ] **O-460** | P2 | S | Backpressure: очередь jobs с явным отказом при переполнении (не бесконечный рост памяти) — проверить: память
- [ ] **O-461** | P1 | M | Полная сборка workspace не помещается в интерактивный таймаут (`cargo check --workspace` > 600 s) — добавить `cargo check --workspace --all-targets` как отдельный ночной job, а в PR — по затронутым крейтам — проверить: время PR-цикла
- [ ] **O-462** | P2 | S | Таймаут-конфиг: единый источник для client/server/worker (сейчас 900 s, 5 s, 2 s в разных местах) — проверить: греп констант
- [ ] **O-463** | P2 | S | Идемпотентность `apply_maintenance_plan` при повторном применении — проверить: двойной вызов
- [ ] **O-464** | P2 | S | Логи ошибок с stable error code для клиентов (не только текст) — проверить: контракт
- [ ] **O-465** | P2 | M | Проверка дискового пространства перед corpus-scale операцией (reembed, rebuild) — проверить: guard
- [ ] **O-466** | P2 | S | Graceful shutdown: дописать checkpoint и завершение фоновых задач (обещано `BACKLOG_500` 23–24) — проверить: тест
- [ ] **O-467** | P2 | S | Деградация при недоступной LLM: wiki/judge не должны блокировать поиск — проверить: независимость путей
- [ ] **O-468** | P2 | S | Наблюдаемый SLA: доля запросов, уложившихся в p95 — проверить: метрику

## 37. Данные и метаданные корпуса

- [ ] **O-469** | P2 | S | Автоматическое определение языка документа (для stemmer/токенизатора) — проверить: смешанный корпус. **Мотивация измерена (2026-12-05):** кросс-лингвальный промах `remote-auth-en` (lex recall@5 0.0, см. O-179) — прямой аргумент; детект языка нужен как вход в политику стемминга/токенизации, сейчас он существует только для декодирования байтов
- [ ] **O-470** | P2 | S | Обогащение датой (source mtime vs content date) и автором как фильтруемые поля — проверить: фасеты
- [ ] **O-471** | P2 | S | Теги из структуры документа (frontmatter YAML) без ручного `set_tags` — проверить: ингест
- [ ] **O-472** | P2 | M | Детекция устаревания источника (file changed but index stale) — показывать в результатах — проверить: сигнал
- [ ] **O-473** | P2 | S | Полнотекстовый поиск по метаданным (author/tag/path) единым механизмом с фильтрами — проверить: консистентность
- [ ] **O-474** | P2 | S | Иерархия документов (parent/child по путям) как навигируемое свойство — проверить: граф
- [ ] **O-475** | P2 | S | Привязка чанка к стабильному якорю (symbol id) — уже частично в code-intel — распространить на markdown-заголовки — проверить: переход после правки
- [ ] **O-476** | P2 | S | Статистика покрытия корпуса (сколько отиндексировано из доступного) в `stats` — проверить: числа
- [ ] **O-477** | P2 | S | Раздельное хранение «источник» и «индекс» состояний (уже `source_manifest`) — добавить жизненный цикл источника — проверить: модель
- [ ] **O-478** | P2 | S | Псевдонимы/aliased wings при переименовании проекта — проверить: сохранение ссылок

## 38. Ручная QA и границы, которые сейчас не закрыты

- [ ] **O-479** | P1 | M | Релизный гейт №3 (Native visual QA на default и compact размерах против live gateway) **не закрыт**: evidence говорит «Two-size layout still needs a person in `rag-mcp-ui`», HTTP-пробы не считаются (`ROADMAP` Final release evidence, 2026-09-11) — проверить: живой прогон человеком
- [x] **O-480** | P1 | M | (трекер `S-06`) **Закрыто найденным evidence, а не моим прогоном:** `docs/qualification/code-intelligence-gap-close-2026-12-05/checks.json` → `final_gates.workspace`: **1880 passed / 0 failed / 4 ignored, exit_code 0**, `clippy: exit 0`, `ui_no_default_clippy: exit 0`, eval-гейты (lex recall@k ≥0.9 / MRR ≥0.75 на `data/eval/repository-v1.json`) exit 0; логи `final-workspace.log`, `final-clippy.log`, `final-rustfmt.log` (19 файлов), `final-frontend.log`. База: HEAD `b85f068`, чистое дерево, 1857 passed. **Важная граница: это сертификат рабочего дерева, а не HEAD** — пока дифф не закоммичен (O-481), зелёный статус на main не распространяется. Собственный `cargo check --workspace` в этой сессии не дошёл до конца (600 s при load average 612 из-за чужой сборки `voxy`) — засчитываю артефакт, а не свой прогон
- [x] **O-481** | P1 | M | **Чужая волна закоммичена (2026-12-06):** code-intel волна и правки второй параллельной сессии ушли в `main` семью логическими коммитами `fd591e8c`…`c9c41ee0` (code-intel backend + MCP project-scope; HTTP/endpoints + explorer; multi-unit qualification; ingest atomicity test; ресурс-отчёт; Node25 storage shim; supersede-маркеры). Дерево после них содержит только след этой (планирующей) сессии: `.gitignore`, `docs/ROADMAP.md`, `docs/refactor/*`, `scripts/refactor_metrics.py`, `scripts/test_refactor_metrics.py`, `docs/OPTIMIZATION_PLAN_20261205.md`, бандлы квалификации — их коммит остаётся за этой сессией. Исходный текст пункта: Определиться с судьбой незакоммиченного дерева. **След этой работы отделён от чужого (пересчитано 2026-12-05 в финальном круге):** мои изменённые отслеживаемые файлы — 6 штук, **+58 / −3** (`.gitignore` +8, `docs/ROADMAP.md` +2/−1, `docs/refactor/BASELINE.md` +9, `BACKLOG.md` +7/−1, `INVENTORY.md` +6, `scripts/refactor_metrics.py` +26/−1); мои новые пути — 2 файла (`docs/OPTIMIZATION_PLAN_20261205.md` 153 КБ, `scripts/test_refactor_metrics.py` 4 КБ) плюс бандл квалификации `docs/qualification/code-intelligence-gap-close-2026-12-05/` (**256 файлов, 8.6 МБ**: md+json ≈ 4.5 МБ, логи и потоки ≈ 3.8 МБ) и `code-explorer-2026-12-05/` (17 файлов, 924 КБ). Остальное в дереве — параллельная сессия: 32 изменённых отслеживаемых файла, +1445 / −72, и новые пути в `crates/rag-code-intel`, `src/`, `web-svelte/src`, `tests/fixtures`. **Коммитить только по этому списку, не `git add -A`**, иначе чужая незавершённая работа уедет в мой коммит. Раньше пункт ссылался на дерево целиком («28 файлов / 1268 вставок»), что перестало быть правдой ещё до записи: дерево под автором планов двигается — проверить: чистое `git status`
- [ ] **O-482** | P2 | S | `improvement-plan.md` «Фаза 1…6» — пересобрать порядок дорог относительно фактического состояния (первые 5 фаз частично выполнены) — проверить: таблицу
- [ ] **O-483** | P2 | S | Дорожная карта `docs/ROADMAP.md` обновлена 2026-09-03 (в шапке), а evidence от 2026-09-11 — синхронизировать дату и ссылки — проверить: шапку
- [ ] **O-484** | P2 | S | Сверить `FEATURES.md` (52 KB, в корне репозитория) с фактической поверхностью инструментов (143 в `RAG_TOOLS=full`) — проверить: список
- [ ] **O-485** | P2 | S | Проверить исторические «выполнено» в `BACKLOG_500.md` (100 `[x]`) выборочно — прецедент расхождения уже был задокументирован в `REFACTOR_PLAN.md` («claimed done — were not») — проверить: выборку 20 пунктов
- [ ] **O-486** | P2 | S | Единый трекер открытых работ вместо четырёх пересекающихся документов — проверить: одну точку входа
- [x] **O-487** | P2 | S | **Закрыто (2026-12-05, своими руками):** прогнал `scripts/refactor_metrics.py`; нашёл и починил устаревшее правило — `:200` относило метод к `db` только по префиксу `src/db/`, а стор давно живёт в `crates/rag-store-duckdb/src/db/`, из-за чего счётчик печатал `db=0 outside=245`. После правки (`scripts/refactor_metrics.py:200-203`, diff 4 вставки / 1 удаление) — `db=245 outside=0`. Исторические колонки `docs/refactor/BASELINE.md` не переписываю: файл сам объявляет их frozen-входами (строка 106 о разных правилах подсчёта); свежие цифры внесены в O-224/O-222/O-488 Дополнено тем же кругом: `store_bucket()` и `length_buckets()` вынесены в функции (`scripts/refactor_metrics.py:170-186,200-206`), итог печатает `buckets: >80=… >100=… >200=…` из одного прохода, потому что пересчёт `--long` через awk по отступам `%5d` даёт +6 функций на каждом пороге; добавлен `scripts/test_refactor_metrics.py` (12 проверок, stdlib, формат CI-гейта `scripts/test_*.py`).
- [x] **O-488** | P2 | S | **Пересчитано (2026-12-05, текущее рабочее дерево):** production-функции 3 204 → **4080**; длиннее 80 строк 255/254 → **320** (76 `src/`, 244 `crates/`); длиннее 200 → **60** вместо «46»; LOC `src/` 149 172 → **71 952**, `crates/` 21 620 → **142 481**, `tests/` 6 646 → **7 286** (код переехал в крейты, это не потеря). Про правило `--long N` уточнение то же: аргумент — число самых длинных функций, а не порог (в выдаче 400 штук минимум = 68 строк, 200-я = 107). Числа — статус рабочего дерева до коммита (O-481) Разделение по состоянию дерева важно: `b85f068` (HEAD) даёт 4 054 функции / >80=317 / >100=222 / >200=58, а незакоммиченное дерево поверх него — 4 080 / 320 / 226 / 60. Два прогона живого дерева с разницей в минуту расходятся, поэтому цифры в плане сняты с отчепленного worktree и помечены коммитом или словом «рабочее дерево».

## 39. Мелкие, но реальные улучшения

- [ ] **O-489** | P2 | S | Единый CLI-парсер `clap` для всех bin-ов и общее `bootstrap::open_offline` (`refactor/PLAN.md` Stage 4) — проверить: бинари
- [ ] **O-490** | P2 | S | `--json` стабильный вывод во всех CLI-командах (ключи отсортированы) — проверить: golden
- [ ] **O-491** | P2 | S | Табличный человекочитаемый вывод по умолчанию для `status`/`stats` — проверить: вывод
- [ ] **O-492** | P2 | S | `--help` с примерами на каждый бинарь — проверить: текст
- [ ] **O-493** | P2 | S | Shell completion (bash/zsh/fish) для CLI — проверить: генерацию
- [ ] **O-494** | P2 | S | Единое именование файлов квалификации (`docs/qualification/<тема>-<дата>/README.md`) — проверить: конвенцию
- [ ] **O-495** | P2 | S | Скрипты `scripts/*` — добавить unit-тесты каждому (часть уже в CI, `dc81ad5`) — проверить: покрытие
- [ ] **O-496** | P2 | S | Прогревать кэш токенизатора при старте, а не на первом запросе — проверить: латентность первого запроса
- [ ] **O-497** | P2 | S | Уведомление в ответе, когда результат ограничен бюджетом работы («не доказано», а не «ничего нет») — проверить: поле
- [ ] **O-498** | P2 | S | Стабильный порядок ключей во всех JSON-ответах — проверить: diff
- [ ] **O-499** | P2 | S | Единые единицы времени (ms) и размеров (bytes) в отчётах — проверить: консистентность
- [ ] **O-500** | P2 | S | Версионировать формат diagnostic-артефактов (qualify/smoke скрипты) — проверить: поле version
- [ ] **O-501** | P2 | S | Подавить дублирующий stderr-лог при кратных вызовах одного инструмента — проверить: лог
- [ ] **O-502** | P2 | S | Явный `dry_run` для всех мутирующих инструментов (сейчас только у части) — проверить: поверхность
- [ ] **O-503** | P2 | S | Таймаут по умолчанию для LLM-вызовов вместо ожидания (см. `RAG_RERANK_*` timeout) — проверить: конфиг
- [ ] **O-504** | P2 | S | Единый путь чтения тела ответа провайдера (размер/лимит/парсинг) для embeddings/rerank/judge — проверить: дедуп
- [ ] **O-505** | P2 | S | Проверка совместимости `lin` vs `legacy-duckdb` на одном файле БД до открытия — проверить: ошибку
- [x] **O-506** | P1 | S | **Закрыто (2026-12-06) одним финальным прогоном на итоговом дереве:** все три стека прогнаны вместе, не по отдельности. Rust: `cargo +stable test --workspace --locked` — 1883 passed, 0 failed, 4 ignored (22 таргета); `cargo +stable clippy --workspace --all-targets --locked -- -D warnings` и `-p rag-mcp-ui --no-default-features` — exit 0; три retrieval-гейта — exit 0, `failed_thresholds: []`; `rustfmt --edition 2024 --check` по всем 17 изменённым/новым `.rs` — exit 0. Python: `for test in scripts/test_*.py; do python3 "$test"; done` — 14 сюит, 0 падений (это надмножество `scripts/*_rust_compiler*.py`). Фронтенд: `npm run check` 0 ошибок/0 предупреждений, `npm run lint` exit 0, `npm test` 273 passed в 38 файлах, `npm run build` exit 0. По ходу ворот вылезли и исправлены две причины: неиспользуемый `io::Read` в `src/bin/rag_rust_coverage.rs` (после S-06) и два `exactOptionalPropertyTypes` в `web-svelte/src/components/code/GitInvestigation.test.ts` (фикстура из типизированной константы `CodeGitChange` вместо спреда `changes[0]` при `noUncheckedIndexedAccess`). Не выполнено: `shellcheck scripts/*.sh` — бинаря нет на хосте (exit 127), shell-скрипты в этом круге не менялись. `scripts/check-fmt-changed.sh` локально печатает «no Rust lines changed» (диффит только `merge-base..HEAD`), поэтому формат проверен напрямую
- [x] **O-507** | P1 | S | **Закрыто (2026-12-05) веткой «убрать из отчёта»:** `db_threads_setting()` удалён из `src/http_api/resources.rs`, `/v1/resources` больше не отдаёт `threads`/`memory_limit`, в `web-svelte` убраны поля из `src/api/types.ts` и обе строки панели «База данных» в `ResourcesView.svelte` (подсказка на `:126` объясняет, почему их нет). Проверено по коду: `rg "RAG_DB_THREADS|RAG_DB_MEMORY_LIMIT"` оставляет только текст подсказки и документы; в `crates/rag-store-duckdb/src/` нет ни `apply_performance_pragmas`, ни `env::var` этих переменных (`db/sync.rs:88` читает только `HOSTNAME`). Документы приведены: `refactor/BACKLOG.md:21` (4→3 группы), `refactor/INVENTORY.md` (строка env-таблицы помечена superseded + дата-примечание, `Per module` тоже), `refactor/ARCHITECTURE.md:209-213`. Закрытие относится к рабочему дереву до коммита (O-481). Применять прагмы через `StoreOptions` — отдельное решение, lin их не поддерживает
- [ ] **O-508** | P2 | S | Самые большие функции репозитория — два legacy-бинаря за `--features legacy-duckdb`: `src/bin/bench_duckdb_vs_lin.rs:491 main` **2201** строка и `src/bin/migrate_to_lin.rs:465 migrate_into` **2102** (вместе 4 303 строки, то есть 2 функции дают больше кода, чем все 8 функций root `src/` сверх 200 строк). Не трогать до entry-условия из `docs/refactor/BACKLOG.md` («before upgrading legacy migration tools»), но и не считать «46 over 200» полной картиной — проверить: тот же замер после миграции тулзов

- [x] **O-509** | P2 | S | **Закрыто (2026-12-05):** цифры в `docs/refactor/` выглядели устаревшими, но оказались датированными снимками — `BASELINE.md:14-15` («before = `facf533` 2026-11-09», «after = Stage 9 2026-11-11»), `INVENTORY.md:3`, а `INVENTORY.md:98,100` живут под `## Historical record`, поэтому `src/db/store.rs` там не мёртвый путь. Скрипт воспроизводит снимок точно: на checkout `facf533` даёт `src=149 172`, `crates=21 620`, `tests=5 162`, 255 функций >80 (сплит 218 `src/` + 37 `crates/`) — совпадает с таблицей до строк. Сделано: в `BASELINE.md:5-12`, `BACKLOG.md:38-42`, `INVENTORY.md:74-79` добавлены строки «снимок на <дату>» с текущими цифрами и указанием, чем их переснять; перезаписи before/after нет. Проверено: вывод `python3 scripts/refactor_metrics.py` в отчепленных worktree `facf533`, `5d65f9a~1`, `b85f068` против текста документов.
- [x] **O-510** | P2 | M | Артефакты eval хранят отпечатки содержимого, но никто не проверяет, что они ещё сходятся: `data/eval/repository-v1.rerank-mock-compare.json` и `data/eval/repository-v1.rewrite-mock-compare.json` (коммит `39184d7`, 2026-10-24) несут `dataset_content_hash = 448dee4471cdfba9…`, а `dataset_content_hash(&args.dataset)` = blake3 от файла датасета (`src/eval/mod.rs:43-48`, `crates/rag-store-duckdb/src/util/hash.rs:13-15`) для текущей версии даёт `38bb91565c61f553…` — датасет менялся позже (`8cb9d63`, 2026-11-11, «point the repository dataset at the moved review.rs»). Старейший артефакт `data/eval/repository-v1.baseline.json` (`measured_on: 2026-09-05`, формат `sha256`-карты уже существует) проверен 2026-12-05: из 17 отпечатков совпадают 2, 13 устарели, 2 пути удалены (`src/review.rs`, `src/graph/extract.rs` — их переносили `759f905`/`760e3b6`, датасет поправили, а снимок нет). Его числа (lex recall 0.9167 / mrr 0.7403 на 399 чанках) при этом не согласуются с комментарием CI (`.github/workflows/checks.yml:45-46`: «recall@k 0.917, MRR 0.807»), а mrr 0.7403 ниже гейта `--min-mrr 0.75` — то есть ни один артефакт не описывает текущее состояние, и поле `mrr` в отчёте ≠ `reciprocal_rank` в A/B-отчёте (разные метрики, путать нельзя). Проверено мной сейчас: `python3`-сверка sha256 по карте baseline + прогон ворот на рабочем дереве → recall@5 0.9583 / mrr 0.8153 — проверить: шаг CI или `scripts/`-скрипт, который пересчитывает отпечатки (`dataset_content_hash`/`sha256`) и падает на рассогласовании либо требует пересъёмки артефакта. **Закрыто 2026-12-06:** тест `committed_ab_compare_artifacts_match_the_current_dataset` (`src/eval/mod.rs`, идёт в CI-шаге `cargo test --workspace`) — красный на старых артефактах (448dee44… ≠ 38bb9156…), зелёный после пересъёмки обоих A/B mock-профилями (`--warmup 1 --repeat 3`) на текущем датасете; `baseline.json` объявлен историческим commit-pinned снимком в `docs/EVAL_REPOSITORY.md` и не гейтится. Побочная находка пересъёмки: сторона A двух прогонов с идентичным профилем разошлась на 2 из 24 запросов (`sync-offline-ru`, `clipper-roadmap-ru`) — недетерминизм hybrid-пути, см. O-512
- [ ] **O-511** | P3 | S | Инвентарь тестов коллектора строится без `rust_cfg`: `runtime_coverage::prepare` парсит сырые тексты через `parse` (`crates/rag-code-intel/src/code_index/runtime_coverage.rs:107-127`), а приём артефакта в снапшоте сверяет идентичность тестов по cfg-разрешённому представлению (`:258-271`). Триггер **не подтверждён** и остаётся гипотезой: бин берёт имена из `cargo test --list` и жёстко падает на отсутствии или двусмысленности идентичности (`src/bin/rag_rust_coverage.rs:209-212`), то есть расхождение видно как ошибку сборки, а не как тихую потерю. Гипотеза ограничена случаем, когда снапшот и снимок покрытия собраны с разными cfg. Проверить: фича, включающая `#[test]` только при `--features x`, два снимка (с фичей и без), и решить, гонять ли `prepare()` через `prepare_for_view(CaptureView::Tests)`
- [x] **O-512** | P1 | M | **Найдено пересъёмкой 2026-12-06 (O-510):** hybrid-путь недетерминирован между прогонами на идентичном корпусе и профиле. Два A/B-прогона с одним и тем же `settings-a` (`hybrid-default`, mock-эмбеддер, свежая временная база на каждый прогон) дали разные метрики стороны A на 2 из 24 запросов: `sync-offline-ru` (RR 0.2 против 0.25) и `clipper-roadmap-ru` (recall 1.0 против 0.0). Это шум в per-query сравнениях A/B и потенциальный флак CI-гейта hybrid-фикстуры (`--min-recall-at-k 0.95`). **Закрыто 2026-12-06, три источника, каждый с красным тестом/пробой до фикса:** (1) `fuse_rrf` тай-брейчил равные RRF-скоры по случайному `chunk_id` (`crates/rag-store-duckdb/src/db/search.rs`) — заменено на `stable_score_order`; красный тест `rrf_ties_order_by_document_identity_not_random_chunk_id`. (2) BM25-ветка сортировала равные скоры по `chunk_id` (`fts.rs:1548` RAM-путь, `:1528-1535` mmap-fallback), а `hydrate_bm25_hits` усекал до top_k в этом случайном порядке — состав кандидатов менялся между прогонами; фикс: гидратация продолжается через всю тай-группу на границе top_k, затем `stable_score_order` + truncate (бюджет чтения растёт только на размер тай-группы); красный тест `bm25_ties_truncate_by_document_identity_not_random_chunk_id` (8 идентичных документов, chunk ids в обратном порядке: до фикса выбирался doc-7). (3) Document id — тоже случайный UUID на каждый ingest (`src/wiki/write.rs:757`), поэтому тай-брейк по `document_id` невоспроизводим между свежими базами: `stable_score_order` расширен до score → `document_uri` (стабильный естественный ключ) → document_id → chunk_index → chunk_id; тест `rrf_ties_order_by_uri_before_random_document_id`. Проверка после всех трёх фиксов: четыре идентичных прогона `eval --modes hybrid` на `repository-v1.json` — ноль различий per-query, идентичные macro (recall 0.625 / MRR 0.3819 / nDCG 0.4426); vec- и lex-пробы (по два прогона) тоже чистые; сторона A обоих A/B-артефактов, переснятых после фикса разными запусками eval, совпадает запрос-в-запрос. Остаток (теоретический, не наблюдался): порядок vec-снапшота (`sort_snapshot_chunks`) и mmap-окно BM25 всё ещё ключуются по случайным id внутри одного ingest — между свежими базами тай-группы за границей окна могут дать разный состав; наблюдений после фикса нет. **Дополнено 2026-12-06 (новый круг gap-improve): остаток mmap-окна переведён из теоретического в измеренный и частично закрыт.** Четвёртый источник — глобальное mmap-окно BM25 (`fts.rs:1519-1542`): оконный скорер `lin` (`score_terms_top_k`, ревизия `58444cf`, `src/disk/index.rs:735-767`) разрешает равные скоры по строковому id документа, а rag кладёт в индекс случайный `chunk_id` (`fts.rs:772`), поэтому тай-группа, пересекающая край окна, усекается по случайному id ещё до гидратации. Красный тест `bm25_window_edge_ties_truncate_by_document_identity` (30 идентичных документов > окна `max(2*top_k,24)=24`, chunk ids в обратном порядке: до фикса возвращался doc-6, uri-минимум doc-0 выпадал за окно). Фикс: глобальная ветка расширяет существующий fallback на полный пересчёт (`score_terms_top_k(..., None)`) случаем `edge_tie` — когда срез top_k попадает в тай-группу, доходящую до края окна (`exhausted_window && score[last] == score[top_k-1]`); гидратация затем режет детерминированно по `stable_score_order`. Триггер редок на реальных корпусах (разные скоры), цена — полный пересчёт только при тай-группе на краю. Тест зелёный, четыре тай-теста вместе — 4 passed. **Не закрыто (На решение, P1, измеренный механизм):** scoped-bitset ветка (`fts.rs:1494`, окно ровно `Some(top_k)`) делит тот же дефект, но её срез всегда на краю окна, поэтому безопасный фикс требует увеличения окна (цена на горячем пути MCP-запросов с фильтрами wing/room не измерена) — вынесено на решение. Порядок vec-снапшота (`sort_snapshot_chunks`, `search.rs:1570`) остаётся теоретическим остатком (не наблюдался)
## Приоритетная выжимка (что даёт максимум эффекта)

| # | Пункт | Почему первым |
|---|---|---|
| 1 | **O-481** | Кодовые закрытия прошлой сессии (O-112, O-142, O-153, O-289, O-455, O-480) уже в `main` (`b85f068`…`c9c41ee`, 2026-12-06). Незакоммиченный остаток: 24 изменённых tracked-файла (+904/−381, включая код этой сессии, новый круг S-01/S-02 и переснятые `data/eval` A/B-артефакты), этот план, `scripts/test_refactor_metrics.py` и квалификационные каталоги (`code-intelligence-gap-close-2026-12-05`, `code-explorer-2026-12-05`); коммит только поимённым списком |
| 2 | **O-124**, **O-123** | G-06 и G-07 — два оставшихся открытых пункта трекера; требуют admit-хоста и новой разметки, на busy-машине не делаются |
| 3 | **O-144** (S-03) | Снимает статус «report-only» с `affected_tests` — меняет продукт |
| 4 | **O-180** | Векторный снапшот под мьютексом (~4 s cold) — одна точка, ощутимая на latency |
| 5 | **O-456**, **O-457** | Обещания отмены/восстановления из `ROADMAP` без chaos-покрытия: надёжность сейчас на доверии (атомарность ingest закрыта O-455, `67ba0e8`) |
| 6 | **O-047** | Векторы как JSON-текст — уже стоили −7% на insert |
| 7 | **O-001** | Mock A/B переснят на актуальном датасете (recall +0.208, но `mcp-connect` 1.0→0.0); прирост на реальном rerank-провайдере не измерен — нельзя ни включить по умолчанию, ни снять |
| 8 | **O-379**, **O-366** | Долг конфигурации (env вне `Config`) и безопасности (rmcp advisory) |
| 9 | **O-078** | Чанкер не переиспользует tree-sitter, который уже в зависимостях и в индексе — дёшево, потому что грамматики подключены |
| 10 | **O-032** | Кандидатный пул и top-k связаны: реранг/гибрид не развести по бюджету |
| 11 | **O-159**, **O-161** | Insert-скорость и размер БД — то, что пользователь чувствует на первом ингесте |
| 12 | **O-222**, **O-224** | Точки архитектурного долга с измеренными числами (86 `blocking_section`, длинные функции) |
| 13 | **O-306** | Парити-тесты MCP↔HTTP по 143 инструментам — без них регрессии едут unnoticed |
| 14 | **O-324** | Eval без RAGAS-совместимости: метрики нельзя сравнить с внешними baseline |
| 15 | **O-340** | Watcher есть, лага source→index нет в метриках — «почему не нашлось» нерасшифровуемо |
| 16 | **O-343**, **O-344** | Капы и таймауты тихо меняют исход обслуживания (`OPTIMISATION_AUDIT` Point 3) |
| 17 | **O-479** | Релизный гейт №3 висит на человеческом прогоне двух размеров — последний незакрытый пункт gate |
| 18 | **O-442**, **O-441** | Закрыто `c9c41ee` (2026-12-06): шапки BACKLOG_500 и improvement-plan объявлены историческими со ссылками на этот план |
| 19 | **O-083** | Parent-child хранится, но не используется при попадании в дочерний — бесплатное качество контекста |
| 20 | **O-512** | Закрыто 2026-12-06: три источника тай-брейков по случайным UUID устранены (RRF-fusion, BM25-усечение, uri-приоритет); четыре идентичных hybrid-прогона — ноль различий. Новый круг 2026-12-06: четвёртый источник (глобальное mmap-окно, тай-группа на краю) измерен красным тестом и закрыт `edge_tie`-fallback; scoped-bitset окно — измеренный остаток на решение |

### Закрыто сегодня, проверено по коду (не по документу)

Двадцать два пункта закрыты по коду текущего дерева — помечены `[x]` с ссылкой по правилу №3, а
не удалены. Десять оказались сделанными ранее (в том числе O-455 — его закрыла параллельная сессия; тест теперь в `main`, `67ba0e8`), три (O-487, O-488, O-509) закрыты измерением
в этой сессии, два (O-195, O-507) — удалением inert-ручек из отчёта и документов, два (O-441, O-442) —
шапками superseded-документов (`c9c41ee`, проверено 2026-12-06), ещё один
(O-506) — единым финальным прогоном всех трёх стеков на итоговом дереве, O-510 (2026-12-06) —
тестом свежести A/B-артефактов плюс их пересъёмкой на текущем датасете, и O-512 (2026-12-06) —
тремя детерминированными тай-брейками с красными тестами и чистой четырёхпрогонной пробой.
Отдельно вне этой арифметики: O-143 (qualification-прогон 2026-12-06) и O-481 (чужая волна
закоммичена `fd591e8c`…`c9c41ee`; коммит следа этой сессии остаётся открытым действием
по поимённому списку):

| Пункт | Чем доказано |
|---|---|
| **O-003** | `rerank_top_n` = `RAG_RERANK_TOP_N`, дефолт 50 — `crates/rag-store-duckdb/src/config.rs:155`, 11 обращений |
| **O-112** (S-01) | `docs/qualification/code-intelligence-gap-close-2026-12-05/checks.json`: 10 smoke-проверок test-view, 1183 метки сохранены на format95 |
| **O-142** (S-05) | регрессии `git_impact.rs:906`, `:1111`, `:885` + README «sparse boundary defect repaired» |
| **O-153** (S-04) | `checks.json`: `frontend_tests: 272`, `browser_checks: 9`, `final_gates.frontend.production_build: "pass"`, `web-svelte/dist/` |
| **O-154**, **O-289** | `src/http_api/auth.rs:250-254` + тест `:1165-1169` |
| **O-290** | SSRF: `src/web_ingest.rs:255,263` (схема), `:85-143` (loopback/private/link-local), перепроверка редиректа в `src/ingest.rs:265` |
| **O-480** (S-06) | `checks.json → final_gates.workspace`: 1880 passed / 0 failed / 4 ignored, Clippy exit 0 — переснято в финальном круге 2026-12-05: 1881 passed / 0 failed / 4 ignored (+1 тест — чужой O-455); актуальные ворота 2026-12-06: 1883 passed / 0 failed / 4 ignored; финальные ворота этой сессии (2026-12-06, после O-512): 1895 passed / 0 failed / 4 ignored по всем таргетам, оба Clippy exit 0, три eval-гейта exit 0, release/legacy/MSRV/cargo-deny/python/smoke зелёные; `shellcheck scripts/*.sh` падал на SC2086 в `check-fmt-changed.sh:74` — это же падение воспроизводилось в CI на `main` (run 47594304546, единственный красный job). **Закрыто 2026-12-06 (новый круг, S-01):** директива `# shellcheck disable=SC2086` перенесена с `rc=0` на строку `xargs -0 $RUSTFMT_CMD …` (`scripts/check-fmt-changed.sh:72-74`), `shellcheck scripts/*.sh` rc=0 |
| **O-161** | не требуется: `in_placeholders` — 0 совпадений, `IN (` — 2 (константа и `#[cfg(test)]`); цифра «15 мест» из `docs/refactor/PLAN.md`:62 не воспроизводится |
| **O-455** | `src/ingest/tests.rs:751` (тест параллельной сессии, в `main` с `67ba0e8`): отказ провайдера в середине батча → нет ни строки документа, ни узла графа, `list_documents()` = 2; финальные ворота 1881/0/4 exit 0 |
| **O-487** | Прогнал `scripts/refactor_metrics.py` и починил устаревшее правило `:200` (стор переехал в крейт): было `db=0 outside=245`, стало `db=245 outside=0`; diff 4 вставки / 1 удаление |
| **O-488** | Пересчёт тем же скриптом: 4080 production-функций, 320 >80 (76 `src/`, 244 `crates/`), 60 >200, LOC 71 952 / 142 481 / 7 286 — прежние цифры `BASELINE.md` и `BACKLOG_500.md` устарели |
| **O-509** | Снимки `docs/refactor/` помечены датой и ссылкой на пересъёмку; `scripts/refactor_metrics.py` на checkout `facf533` воспроизводит `BASELINE.md` до строк (149 172 / 21 620 / 5 162 / 255; сплит 218+37) |
| **O-507** | `db_threads_setting()` удалён из `src/http_api/resources.rs`; `rg "RAG_DB_THREADS\|RAG_DB_MEMORY_LIMIT"` остаёт только текст подсказки `ResourcesView.svelte:126` и документы; в `crates/rag-store-duckdb/src/` нет `apply_performance_pragmas` ни одного `env::var` этих переменных |
| **O-195** | Снят как постановка: переносить в `StoreOptions` нечего (см. O-507) — возврат возможен только вместе с `StoreOptions` |
| **O-506** | Один финальный прогон 2026-12-06 на итоговом дереве: workspace 1883 passed / 0 failed / 4 ignored, оба Clippy exit 0, три eval-гейта `failed_thresholds: []`, 14 Python-сюит без падений, `rustfmt --check` по 17 файлам exit 0, фронтенд 273 passed + check/lint/build; `shellcheck` не запускался (нет бинаря) |
| **O-441**, **O-442** | `c9c41ee`: шапка `docs/BACKLOG_500.md` «Superseded 2026-12-05 by OPTIMIZATION_PLAN_20261205.md»; шапка `improvement-plan.md` «Статус на 2026-12-05» с разбором §1–§7; проверено чтением обоих файлов 2026-12-06 |
| **O-510** | Тест `committed_ab_compare_artifacts_match_the_current_dataset` (`src/eval/mod.rs`): красный на хэше `448dee44…`, зелёный после пересъёмки обоих A/B-артефактов на `38bb9156…`; `baseline.json` объявлен историческим снимком в `docs/EVAL_REPOSITORY.md` |
| **O-512** | Три красных теста (`rrf_ties_order_by_document_identity_not_random_chunk_id`, `bm25_ties_truncate_by_document_identity_not_random_chunk_id`, `rrf_ties_order_by_uri_before_random_document_id`) → фиксы `fuse_rrf`, `hydrate_bm25_hits`, `stable_score_order` → четыре идентичных hybrid-прогона с нулём per-query различий; сторона A обоих переснятых A/B-артефактов совпадает запрос-в-запрос. Дополнено 2026-12-06 (новый круг): четвёртый красный тест `bm25_window_edge_ties_truncate_by_document_identity` (30 документов > окна 24, до фикса doc-6) → фикс `edge_tie`-fallback в глобальной mmap-ветке `fts.rs:1526-1542`; 4 тай-теста вместе зелёные. Scoped-bitset окно — измеренный остаток, На решение |

Граница этого списка (обновлено 2026-12-06, новый круг gap-improve): кодовые закрытия прошлой сессии
закоммичены в `main` (`b85f068`…`c9c41ee`). Незакоммиченными остаются 24 изменённых tracked-файла
(+904/−381): код этой сессии (project-скоупинг семи MCP-инструментов + регрессионный тест,
тест свежести eval-артефактов, numeric-whitelist HTTP + тест, process-group kill коллектора
покрытия + тест, три детерминированных тай-брейка поиска O-512 + три теста, honest-комментарий
`beyond_cap`, доки `project` в query-типах), новый круг (S-01 перенос shellcheck-директивы
`check-fmt-changed.sh`, S-02 `edge_tie`-fallback глобального mmap-окна BM25 + четвёртый тест
`bm25_window_edge_ties_truncate_by_document_identity`), переснятые
`data/eval/*-compare.json`, документы (`docs/refactor/*`, `ROADMAP.md`, `EVAL_REPOSITORY.md`,
этот план), `scripts/refactor_metrics.py` + `scripts/test_refactor_metrics.py`, `.gitignore`
и квалификационные каталоги — их закрепление требует поимённого коммита (O-481).

### Добавлено измерением в финальном круге (2026-12-05)

- **Новый пункт O-510 (P2/M)**: два закоммиченных A/B-артефакта eval несут `dataset_content_hash` от другой
  версии датасета (448dee44… против 38bb9156… у текущей; датасет менялся в `8cb9d63` позже артефакта `39184d7`),
  а старейший снимок `repository-v1.baseline.json` (`measured_on: 2026-09-05`) проверен по его же `sha256`-карте:
  совпали 2 отпечатка из 17, 13 устарели, 2 пути удалены (`src/review.rs`, `src/graph/extract.rs`). Механизм
  фиксации свежести в репозитории есть, проверки на него нет ни в одной вороте.
- **O-377 закрыт частично**: артефакты eval-гейтов добавлены в `.gitignore:34-40`, проверено реальным прогоном
  ворот — `git status --porcelain` больше не показывает `eval-example.json`. Остаток требует решения (см. «На решение»).
- **Аннотации с цифрами** у O-001, O-002, O-049, O-179 (P2 → P1 с причиной), O-334, O-401, O-469: замеренный
  lex-прогон `repository-v1` (0.9583 / 0.8153, шесть промахов, таблица в §25) и mock-rerank A/B
  (+0.208 recall, но `remote-auth-en` 1.0 → 0.0).

### Поправлены формулировки, не выдержавшие сверки

- **O-078**: пункт строился на докстринге `src/chunking/code_structure.rs:1` («tree-sitter is
  not available in the offline build environment»). tree-sitter с 17 грамматиками давно в
  `crates/rag-code-intel/Cargo.toml:30-53` и используется индексом (`code_index/ruby.rs:703`),
  а корневой крейт зависит от `rag-code-intel` (`Cargo.toml:38,100`). Смысл пункта изменился с
  «внедрить AST» на «переиспользовать готовые грамматики в чанкере», объём L → M.
- **O-047**: `CAST(? AS FLOAT[])` в `crates/rag-store-duckdb` больше нет (0 совпадений);
  JSON-текст как причина −7% остаётся (`db/store.rs:556`, бинарный путь `:687`).
- **O-160**: литералы `'archived'`/`'tombstone'` — 5 мест, не 26; `ACTIVE_DOCUMENT_SQL` уже
  одна (`db/fts.rs:233`), `enum Layer` уже существует (`crates/rag-mcp-core/src/graph.rs:8`).
- **O-143**, **O-144**, **O-148**: трекер отмечает вехи `[x]`, но requirement ledger
  квалифицирует только поддерживаемое подмножество; пункты сужены до реального остатка.

## Правила использования этого плана

1. Пункт закрывается только с доказательством (тест/замер/скриншот/артефакт квалификации).
2. Приоритет не меняется «на глаз»: изменение — с причиной в PR.
3. Если пункт оказался уже сделанным — помечать `[x]` со ссылкой на код, а не удалять.
4. Новые пункты добавляются только с привязкой к коду или документу-источнику.
5. Каждой крупной фиче — контрактный документ в `docs/` (см. O-444).
