# Plan 015b: Port Offline Engine (mapping, excel, payload) & CLI `template` / `validate` with Fixture Parity

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git status -sb && cargo test --workspace`
> Confirm Plan `015a` is complete (all 32 `MessageCode` variants, `Status` enum, `Settings::ensure_mapping_file`, and `ProfileData` live in `crates/hssk-core`) before starting `015b`.
>
> **Master architecture**: see [015-native-gpui-and-login.md](015-native-gpui-and-login.md).

## Status

- **Priority**: P1
- **Effort**: L
- **Risk**: MED (Excel coercion quirks, lossless YAML defaults editing, zero-PII payload validation, and workbook column order must match Python exactly)
- **Depends on**: [015a](015a-phase1-remediation-and-contracts.md)
- **Category**: architecture / offline engine parity
- **Planned at**: commit `36f9b00` (v1.18.0), 2026-11-25

## Why this matters

Phase 2 ports the complete offline Excel-to-payload engine (`mapping.py`, `excel/{reader,coerce,template}.py`, `payload/{templates,models,builder,update_builder}.py`) and exposes `hssk template` and `hssk validate` in `hssk-cli`. Because offline checks and template generation require zero portal network access and drive the GUI's offline mode as well as all Phase 3 batch runs, getting column ordering, Vietnamese decimals, day-first dates, BMI rounding, zero-PII validation errors, and exact payload JSON shapes right here eliminates downstream network surprises.

## Decisions already made (maintainer-approved — do not relitigate)

1. **Facility-ID (`healthfacilitiesId`) fallback guard**: `builder::build` always stamps `profile.healthfacilities_id` onto `medicalRecordInfo.healthfacilitiesId` when non-empty. If `profile` is absent or lacks `healthfacilities_id`, `mapping.yaml`'s `defaults.medicalRecordInfo.healthfacilitiesId` (or, in `update` mode, the fetched existing record's `healthfacilitiesId`) may populate it. Validate-only schema parity (`payloads_create.json`) stays independent; a `require_facility` pre-send check (`ensure_facility_resolved`) blocks live/dry-run batch submission only when the final payload's `healthfacilitiesId` is null or blank.
2. **Column ordering preserved**: `MappingConfig.columns` uses `IndexMap<String, ColumnSpec>` (never `HashMap` or `BTreeMap`) so generated Excel templates preserve the exact column sequence of `mapping.yaml` + `mapping.update.yaml`.
3. **Zero PII in payload validation errors**: `validate_payload` reports JSON field paths + failure reasons only — never echoes offending cell/input values (`src/hssk/payload/builder.py:26-39`).

## Current state

Python reference modules & Phase 0 parity fixtures inspected at `36f9b00`:
- `config/mapping.example.yaml` (131 lines) & `config/mapping.update.example.yaml` (16 lines): uses inline flow mappings `{ target: ..., type: ..., required: true }`, top-level comments, inline `# ...` comments, `computed.bmi`, `search` (`profileStatus: "1"`, `page: 1`, `size: 20`, `multi_match: skip`), and `defaults` (`normal_desc_value`, `medicalRecordInfo`, `medicalPatientDetailInfo`).
- `src/hssk/mapping.py` (240 lines): `ColumnType = Literal["str", "int", "float", "str_num", "datetime", "list"]`, `extra="forbid"` (`deny_unknown_fields`), `_check_identifier`, `_merge_overlay_columns` (base-wins on key collision), `load_mapping`, `filter_for_delete`, lossless comment-preserving `save_record_defaults`.
- `src/hssk/excel/reader.py` (100 lines): 1-based `header_row`, skips all-blank rows, raises `ConfigError` with `FILE_MISSING_COLUMNS` / `FILE_DUPLICATE_COLUMNS`, emits `LOG_UNMAPPED_COLUMNS` once.
- `src/hssk/excel/coerce.py` (225 lines): `_RANGES` (`pulse: 30..220`, `temperature: 34..43`, `bloodPressureMax: 60..260`, `bloodPressureMin: 30..160`, `breath: 8..60`, `weight: 1..300`, `height: 30..230`), VN comma/dot decimals, Excel serial (`1899-12-30` epoch) + day-first strings, `default_time`, `str_num`, `list` (`[;\n]+`), BMI auto-calc (round half-to-even), `finishExaminationDate < examinationDate` check.
- `src/hssk/excel/template.py` (534 lines): `"Dữ liệu"` + `"Hướng dẫn"` sheets, header fill/text colors, header comments, freeze row 1, autofilter, collapsible `*Desc` column grouping, 1000-row styled data block (`@`, `dd/mm/yyyy hh:mm`, `0`), 2 italic `#FFF2CC` example rows, data validations, unlocked data cells when `protect = true`.
- `src/hssk/payload/templates.py` (146 lines), `models.py` (143 lines), `builder.py` (124 lines), `update_builder.py` (45 lines): 60 `medicalRecordInfo` fields (`DESC_FIELDS`=20, `MONEY_FIELDS`=21, +19) + 15 `medicalPatientDetailInfo` fields + `serviceList` + `drugList`; `update_builder` adds `concludesDisease` + `deletedServiceIds` + `deletedDrugIds`.
- Parity fixtures already on disk under `tests/fixtures/parity/`:
  - `create_sample.xlsx`, `update_sample.xlsx`, `delete_sample.xlsx`
  - `coerced_create.json` (3 rows: row 2 OK with `bmi: "9.18"` & `diagnosesDischargeList`, row 3 OK with warning `COERCE_RANGE` `pulse=250`, row 4 invalid with `COERCE_CANNOT_PARSE` & `COERCE_DATE_BEFORE`)
  - `payloads_create.json` (2 create payloads with `"healthfacilitiesId": "27084"`)
  - `payload_update.json` (update payload with `"medicalRecordId": 388261169`, `"concludesDisease": null`, `"deletedServiceIds": []`, `"deletedDrugIds": []`)

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format & lint | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| Parity tests | `cargo test -p hssk-core --test offline_parity_tests` | all fixture parity tests pass |
| Workspace tests | `cargo test --workspace` | exit 0 |
| Python baseline | `.venv/bin/pytest -q` | exit 0 |

## Scope

**In scope**:
- `Cargo.toml`, `crates/hssk-core/Cargo.toml`
- `crates/hssk-core/src/lib.rs`, `crates/hssk-core/src/errors.rs`
- `crates/hssk-core/src/mapping.rs`
- `crates/hssk-core/src/excel/{mod.rs, reader.rs, coerce.rs, template.rs}`
- `crates/hssk-core/src/payload/{mod.rs, templates.rs, models.rs, builder.rs, update_builder.rs}`
- `crates/hssk-cli/src/main.rs` (`template` and `validate` commands)
- `crates/hssk-core/tests/offline_parity_tests.rs`

**Out of scope**:
- `api/*`, `pipeline/*`, `report.rs`, `maintenance.rs`, `support_bundle.rs`, `updater.rs` (`015c`)
- GUI changes in `crates/hssk-gui/` (`015d`)
- Changes to `src/hssk/` or `tests/fixtures/parity/`

## Git workflow

- Commit style: `feat(core,cli): port offline mapping, Excel engine, payload builder, and template/validate CLI`
- Do **not** push unless instructed.

## Steps

### Step 1: Dependencies & `HsskError` variants

1. Add workspace dependencies in root `Cargo.toml` and enable in `crates/hssk-core/Cargo.toml` (check crates.io compatibility cleanly via `cargo check`):
   - `calamine` (with `dates` feature for `as_datetime()`)
   - `chrono` (`default-features = false`, `features = ["clock", "std"]`)
   - `indexmap` (`features = ["serde"]`)
   - `rust_xlsxwriter`
   - `serde_yaml` (or `serde-saphyr` if avoiding archived `serde_yaml`; note `yaml-edit` for lossless editing — verify both compile cleanly with `edition = "2024"`!)
   - `yaml-edit` (for lossless YAML `save_record_defaults`; if `yaml-edit` cannot preserve flow-style `{ target: ..., type: ... }` mappings or inline comments on `config/mapping.example.yaml`, write a clean token/indentation-preserving YAML `defaults:` block editor and verify it against `config/mapping.example.yaml`).
2. Extend `HsskError` in `crates/hssk-core/src/errors.rs`:
   - `ConfigStructured { message: String, msg: Option<Msg> }` (or extend `Config` / add `ConfigError` struct carrying `msg: Option<Msg>`, matching `src/hssk/errors.py:15-24` so GUI can localize `FILE_MISSING_COLUMNS` / `FILE_DUPLICATE_COLUMNS`)
   - `PayloadInvalid { message: String, msg: Msg }` (`ROW_PAYLOAD_INVALID`)

### Step 2: Port `crates/hssk-core/src/mapping.rs`

1. Define `ColumnType` (`Str`, `Int`, `Float`, `StrNum`, `Datetime`, `List`, lowercase/`snake_case` `#[serde(rename_all = "snake_case")]`), `MultiMatchPolicy` (`Skip`, `First`, `Error`, `#[serde(rename_all = "lowercase")]`, default `Skip`), `ColumnSpec`, `IdentifierSpec`, `ComputedBmi`, `ComputedSpec`, `SearchSpec`, `DefaultsSpec`, and `MappingConfig` (`#[serde(deny_unknown_fields)]` on every struct).
   - Use `IndexMap<String, ColumnSpec>` for `MappingConfig.columns`.
   - `DefaultsSpec.medical_record_info` and `medical_patient_detail_info` hold `serde_json::Map<String, serde_json::Value>` (converted cleanly from YAML `Value`, preserving arbitrary numbers/booleans/lists/strings/nulls).
   - Implement `validate_identifier(&self)` matching `src/hssk/mapping.py:81-97`:
     - `identifier.column` exists in `columns`,
     - `spec.target == "medicalIdentifierCode"`,
     - `spec.required == true`.
2. Implement `load_mapping(path: &Path, overlay_path: Option<&Path>) -> Result<MappingConfig, HsskError>`:
   - Read raw YAML mapping; if empty document, treat as `{}`.
   - If `overlay_path` is `Some(op)`: fail loudly with `HsskError::Config(...)` if `!op.exists()` (`mapping.py:143-149`); otherwise read overlay and merge only `overlay["columns"]` entries into `base["columns"]` using **base-wins** (`or_insert` semantics) before deserializing into `MappingConfig`.
   - Handle `yaml_value` nulls/empty maps for `defaults.medicalPatientDetailInfo: {}` cleanly.
3. Implement `filter_for_delete(mapping: &MappingConfig) -> Result<MappingConfig, HsskError>` (`mapping.py:157-182`):
   - Retain only columns where `col == &mapping.identifier.column || spec.target == "medicalRecordId"`, preserving order.
   - Require at least one retained column with `spec.target == "medicalRecordId" && spec.required`.
4. Implement `save_record_defaults(path: &Path, record_info: &Map<String, Value>, normal_desc_value: &str) -> Result<(), HsskError>` (`mapping.py:185-240`):
   - Update only `defaults.normal_desc_value` and keys under `defaults.medicalRecordInfo`, preserving comments, column order, and all other top-level blocks (`sheet`, `header_row`, `identifier`, `columns`, `computed`, `search`).
   - Re-validate the written file via `load_mapping(path, None)` (writing atomically so an invalid edit cannot truncate `mapping.yaml`!).

### Step 3: Port `excel/reader.rs` & `excel/coerce.rs`

1. `crates/hssk-core/src/excel/reader.rs` (`src/hssk/excel/reader.py`):
   - `pub struct ExcelRow { pub row_index: usize, pub raw: BTreeMap<String, CellValue> }` (where `CellValue` preserves `Empty`, `String(String)`, `Int(i64)`, `Float(f64)`, `Bool(bool)`, `DateTime(NaiveDateTime)` — preserving raw numeric/date fidelity without lossy stringification!).
   - Load workbook via `calamine::open_workbook_auto(path)` (check `path.exists()` first). Choose `mapping.sheet` if `Some`, or `workbook.sheet_names().first()`.
   - Read worksheet range; compute absolute 1-based row numbers accounting for `range.start().0`.
   - Locate row `mapping.header_row`; trim header strings (`_clean_header`). If not found or empty, return `ConfigError`.
   - For subsequent rows: skip rows where every cell is `Empty` or blank whitespace string; build `raw` map skipping empty headers (if an unmapped duplicate header exists, right-most value overwrites, matching Python dict comprehension).
   - Run `_check_columns`:
     - Missing mapped column (`!present.contains(col)`) → `ConfigError` carrying `Msg(MessageCode::FileMissingColumns, {"name": path.file_name(), "missing": missing_array, "headers": headers_array})`.
     - Duplicate mapped column → `ConfigError` carrying `Msg(MessageCode::FileDuplicateColumns, {"name": path.file_name(), "dups": dups_array})`.
   - Call `on_warning` (if provided) with at most one `Msg(MessageCode::LogUnmappedColumns, {"n": extra.len(), "cols": "'A', 'B'"})`.
2. `crates/hssk-core/src/excel/coerce.rs` (`src/hssk/excel/coerce.py`):
   - Define `RowResult { pub row_index: usize, pub raw: ..., pub values: BTreeMap<String, Value>, pub errors: Vec<Msg>, pub warnings: Vec<Msg> }` with `ok()`, `identifier()`, and `exam_date()`.
   - Exact `_RANGES` constants:
     `("pulse", (30.0, 220.0))`, `("temperature", (34.0, 43.0))`, `("bloodPressureMax", (60.0, 260.0))`, `("bloodPressureMin", (30.0, 160.0))`, `("breath", (8.0, 60.0))`, `("weight", (1.0, 300.0))`, `("height", (30.0, 230.0))`.
   - Implement exact VN decimal parsing (`parse_number`): reject booleans; strip whitespace; `"1.234,5"` (contains both `.` and `,`) → `"1234.5"`; `"36,8"` (contains `,`) → `"36.8"`; validate `is_finite()`.
   - Implement `format_number_str`: `n.fract() == 0.0` → integer string (e.g. `"18"`, `"-0"` normalized to `"0"`), else decimal string trimmed of redundant trailing zeros after `.` (`"55.5"`, `"9.18"`).
   - Implement `coerce_one`:
     - `Str`: trim; for `CellValue::Int(i)` → `i.to_string()`, `Float(f)` → `if f.fract() == 0.0 { (f as i64).to_string() } else { f.to_string() }` (avoiding `"2700020596.0"` if Excel stored an ID as float!).
     - `Int`: `parse_number(v)?.round_ties_even() as i64`.
     - `Float`: `parse_number(v)?`.
     - `StrNum`: `format_number_str(v)?`.
     - `Datetime`: `CellValue::DateTime(dt)` directly; `Int`/`Float` serial using `1899-12-30` + `Duration::days/seconds`; `String` day-first parsing (`%d/%m/%Y %H:%M:%S`, `%d/%m/%Y %H:%M`, `%d/%m/%Y`, `%d-%m-%Y ...`, `%Y-%m-%d ...`). When time is `00:00:00` and `spec.default_time` is `Some(t)` (parsed strictly as `"%H:%M:%S"`), apply that time. Format via `spec.out_format` (supporting strftime `%d`, `%m`, `%Y`, `%H`, `%M`, `%S`).
     - `List`: split on `[;\n]+`, trim, discard empties.
   - Preserve exact error/warning parameter keys from `coerced_create.json`:
     - Missing required: `Msg::new(MessageCode::CoerceMissingRequired).with("col", format!("'{column}'"))`
     - Parse failure: `Msg::new(MessageCode::CoerceCannotParse).with("col", format!("'{column}'")).with("value", repr_cell(value)).with("type", spec.type_str()).with_detail(err)`
     - Range warning: `Msg::new(MessageCode::CoerceRange).with("target", target).with("value", coerced_val).with("lo", lo).with("hi", hi)` (serialize whole `lo`/`hi` cleanly as integers when integral, matching `coerced_create.json` `lo: 30, hi: 220`!)
   - Implement `_compute_bmi` (`(weight / (height/100)^2)` rounded to `cfg.round` with half-to-even `round_ties_even` + `format_number_str`) and `_check_dates` (`finishExaminationDate < examinationDate` → `MessageCode::CoerceDateBefore`).

### Step 4: Port `excel/template.rs` (`src/hssk/excel/template.py` parity)

In `crates/hssk-core/src/excel/template.rs`:
- Implement `make_template(mapping: &MappingConfig, out_path: &Path, examples: bool, protect: bool) -> Result<PathBuf, HsskError>` using `rust_xlsxwriter::Workbook`:
  1. Sheet 1 `"Dữ liệu"`:
     - Row 1 headers in `mapping.columns.keys()` order (using `IndexMap` order):
       - Identifier: fill `#FFE699`, bold 12pt font `#7F6000`
       - Required: fill `#FFC7CE`, bold 12pt font `#9C0006`
       - Optional: fill `#DDEBF7`, bold 12pt font `#1F4E78`
       - Centered wrap text + medium bottom border (`#808080`) + header `Note` (API target, Vietnamese type hint, `(Bắt buộc)`, `_FIELD_HINT`, example value, guide pointer on ID column) + auto-computed column width `[12..=40]`.
     - `set_freeze_panes(1, 0)` and `autofilter(0, 0, 0, last_col)`.
     - Collapsible `*Desc` column grouping (`set_column_range_width` / `group_columns` outline level 1) when contiguous.
     - Data block rows `1..=1000` (0-based Excel rows `1..=1000`, i.e. 1-based rows `2..=1001`): 12pt font, thin `#BFBFBF` borders, per-column number format (`@` for identifier/`str`/`list`, `dd/mm/yyyy hh:mm` for `datetime`, `0` for `int`), and **explicitly `.set_unlocked()` on every data-block cell when `protect == true`** so Excel lets operators edit rows `2..=1001` while row 1 headers stay locked!
     - Example rows (`rows 2..=3` when `examples == true`): italic 12pt `#595959`, fill `#FFF2CC`, date values written as true Excel datetimes (`ExcelDateTime`), warning note on col A (`row 2` & `row 3`).
     - Data validations matching `template.py:255-374` (`_CODE_INT_TARGETS`, `_RANGES` whole/decimal warnings, `_EYE_TARGETS` `0..=10`, `_CIRC_TARGETS` `20..=250`, `examinationDate`, custom `finishExaminationDate >= examinationDate` formula).
     - Sheet protection (`protect_with_options`) when `protect == true` matching `template.py:376-390` (allow format cells/columns/rows, insert/delete rows, sort, autofilter; forbid insert/delete columns and editing locked header row 1).
  2. Sheet 2 `"Hướng dẫn"`: tab color `#FFC000`, guide instructions (`_GUIDE` + vitals reference line from `_RANGES`), and color-swatch legend.

### Step 5: Port `payload/` & Facility Guard

1. `crates/hssk-core/src/payload/templates.rs`:
   - Transcribe `DESC_FIELDS` (20), `MONEY_FIELDS` (21), `record_info_template(normal)`, `patient_detail_template()`, `default_payload(normal)`, `deep_merge(base, override)`, `RECORD_INFO_TARGETS` (60), `PATIENT_DETAIL_TARGETS` (15), `ALL_TARGETS` (75) identically from `src/hssk/payload/templates.py`.
2. `crates/hssk-core/src/payload/models.rs`:
   - Enforce `RECORD_INFO_TARGETS` ≡ `record_info_template` keys (60) and `PATIENT_DETAIL_TARGETS` ≡ `patient_detail_template` keys (15) via unit tests.
   - Implement `validate_payload(payload: &Value) -> Result<(), HsskError>`:
     - Verify top-level object has exact keys `{medicalRecordInfo, medicalPatientDetailInfo, serviceList, drugList}` (`extra="forbid"` behavior).
     - Verify `medicalRecordInfo` keys ⊆ `RECORD_INFO_TARGETS` (missing keys or unknown keys rejected), `medicalPatientDetailInfo` keys ⊆ `PATIENT_DETAIL_TARGETS`, and field value types (`Text`, `IdCode`, `Numeric`, `diagnosesDischargeList: Vec<String>`, `serviceList`/`drugList: Array`).
     - **CRITICAL**: Format validation failure details as `"{loc}: {reason}"` **without** printing the input JSON value so patient PII never enters logs or reports (`HsskError::PayloadInvalid { msg: Msg::new(MessageCode::RowPayloadInvalid).with_detail(detail) }`).
3. `crates/hssk-core/src/payload/builder.rs` & `update_builder.rs`:
   - `validate_targets(mapping: &MappingConfig) -> Vec<String>` (`mapping.columns` targets not in `ALL_TARGETS`).
   - `prepare_base(mapping: &MappingConfig) -> Value` (`default_payload(normal_desc_value)` + `deep_merge` of `mapping.defaults`).
   - `build(row, base, patient_id, medical_identifier_code, profile: Option<&ProfileData>) -> Result<Value, HsskError>` matching `src/hssk/payload/builder.py:75-124`.
   - `build_update(row, mapping, patient_id, medical_record_id, medical_identifier_code, profile, existing_facility_id: Option<&Value>, base_override: Option<&Value>) -> Result<Value, HsskError>`: reuses `build`, seeds `healthfacilitiesId` from `existing_facility_id` when neither `profile.healthfacilities_id` nor `mapping.defaults` already populated it, stamps `medicalRecordId`, ensures `concludesDisease` defaults to `null`, adds `deletedServiceIds: []` and `deletedDrugIds: []`.
   - `ensure_facility_resolved(payload: &Value) -> Result<(), HsskError>`: checks `payload["medicalRecordInfo"]["healthfacilitiesId"]` is non-null and (if string) non-empty after trim; if missing/blank, returns `HsskError::PayloadInvalid` with detail `"medicalRecordInfo.healthfacilitiesId: missing facility ID — reload account profile or configure defaults.medicalRecordInfo.healthfacilitiesId"`. (Keeping this separate from `build()` lets offline fixtures with `profile: None` match `builder.build` behavior while live/dry-run runners enforce the guard before sending!)

### Step 6: Add `template` & `validate` to `crates/hssk-cli` + Parity Tests

1. Update `crates/hssk-cli/src/main.rs` adding:
   - `hssk template [-o hssk_template.xlsx] [-m <mapping>] [--no-examples] [--no-protect] [--update | --delete]` (mutually exclusive `--update` / `--delete`, matching `src/hssk/cli.py:216-232`).
   - `hssk validate -i <input> [-m <mapping>] [--delete]` (matching `src/hssk/cli.py:234-242`; exit 0 if `invalid == 0` else 1). Also validate `validate_targets` upfront.
2. Add `crates/hssk-core/tests/offline_parity_tests.rs`:
   - Read `tests/fixtures/parity/create_sample.xlsx` against `config/mapping.example.yaml`, coerce every row, and assert deep JSON equality with `tests/fixtures/parity/coerced_create.json` (`ok`, `identifier`, `exam_date`, `values`, `errors`, `warnings`).
   - Build create payloads for rows 2 & 3 with `ProfileData { display_name: "", username: "test_27084_u", healthfacilities_id: Some("27084".into()), captured_at: 0.0 }` and assert exact equality with `tests/fixtures/parity/payloads_create.json`.
   - Load `tests/fixtures/parity/update_sample.xlsx` with `mapping.update.example.yaml` overlay, build update payload for row 2, and assert exact equality with `tests/fixtures/parity/payload_update.json`.
   - Load `tests/fixtures/parity/delete_sample.xlsx` with `filter_for_delete`, generate create/update/delete templates with `make_template`, and re-read generated templates with `reader::read_rows` + `coerce_row` verifying example rows coerce cleanly with 0 errors.
   - Verify `validate_payload` rejects unknown fields in `defaults` and **never** includes secret/cell values in the error message.
   - Verify `save_record_defaults` preserves comments & column ordering on a copy of `config/mapping.example.yaml`.
   - Verify `ensure_facility_resolved` passes when populated via `profile`, `mapping.defaults`, or `existing_facility_id` fallback, and fails cleanly when all three are empty.

## Verification

```bash
cargo fmt --all -- --check && \
cargo clippy --workspace --all-targets -- -D warnings && \
cargo test --workspace && \
cargo run -p hssk-cli -- template -o /tmp/hssk_phase2_test.xlsx && \
cargo run -p hssk-cli -- validate -i tests/fixtures/parity/create_sample.xlsx -m config/mapping.example.yaml; echo "validate_exit=$?"
```
Expected:
- `cargo fmt`, `clippy`, and `cargo test --workspace` pass with exit `0`.
- `hssk template` writes `/tmp/hssk_phase2_test.xlsx` cleanly; `hssk validate` on `create_sample.xlsx` reports 2 valid, 1 invalid (row 4) and exits `1` (while `update_sample.xlsx` with update overlay or clean rows exits `0`). Clean up `/tmp/hssk_phase2_test.xlsx`.

## STOP conditions

- `tests/fixtures/parity/{coerced_create.json, payloads_create.json, payload_update.json}` reveals an unresolvable discrepancy in `calamine` datetime/float parsing or `IndexMap` ordering — stop and report the exact row/field mismatch.
- `yaml-edit` corrupts flow-style YAML entries or comments in `config/mapping.example.yaml` during `save_record_defaults` — stop and report before writing an ad-hoc YAML serializer.
- `rust_xlsxwriter` fails to unlock rows `2..=1001` under sheet protection in Excel/LibreOffice or lacks required data-validation rule types — stop and inspect crate docs before shipping broken templates.
