# Documentation Setup

This project now has two documentation paths:

- Sphinx docs under `source/` for project design, checker workflow, and API
  reference pages.
- Optional `pdoc` output for quick browser-friendly API docs from Python
  docstrings.

Use Sphinx when you want the full project docs. Use `pdoc` when you only want a
quick view of `sql/sql_methods.py`.

## Sphinx docs

### 1. Install Sphinx

```bash
pip install sphinx
```

### 2. Build HTML

From the repository root:

```bash
.\make.bat html
```

Then open:

`D:\dotacoach\build\html\index.html`

The Sphinx docs currently include:

- Database plan
- Checker workflow
- Python API reference for `sql.sql_methods`

## pdoc quick reference

### 1. Install pdoc

```bash
pip install pdoc
```

### 2. Write docstrings in Google style

Example:

```python
def get_status(cur):
    """Return the status of the latest dataset run.

    Args:
        cur: SQLite cursor for the current database connection.

    Returns:
        The status string for the latest run, or ``None`` when no runs exist.
    """
```

### 3. Preview docs locally

From the repository root:

```bash
python -m pdoc D:\dotacoach\sql\sql_methods.py
```

`pdoc` will start a local web server and print a URL that you can open in a
browser.

### 4. Export static HTML

```bash
python -m pdoc -o D:\dotacoach\pdoc-html D:\dotacoach\sql\sql_methods.py
```

Then open:

`D:\dotacoach\pdoc-html\sql\sql_methods.html`

### 5. Refresh after edits

When you update docstrings, run the same `pdoc` command again and refresh the
browser page to see the latest content.

## Checker docs

The checker direction is documented in:

- `source/checker_workflow.rst`
- `plan/current_plan.md`

Short version: use a fast no-network checker while editing, then run the full
OpenDota-backed ingestion check manually after a meaningful change set.
