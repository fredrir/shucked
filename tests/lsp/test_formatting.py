"""Tests for LSP document and range formatting."""

import pytest
from tests.lsp.client import LspClient


@pytest.mark.asyncio
async def test_document_formatting_unindented_block(initialized_lsp_client: LspClient):
    """Verify document formatting produces indentation edits for unindented blocks."""
    uri = "file:///tmp/unformatted_test.sh"
    # Unindented if block
    text = """#!/bin/bash
if true; then
echo "unindented body"
fi
"""
    await initialized_lsp_client.open_document(uri, "shellscript", text)
    await initialized_lsp_client.wait_for_diagnostics(uri)

    edits = await initialized_lsp_client.formatting(uri, tab_size=2, insert_spaces=True)
    assert edits is not None, "Formatting should return text edits"
    assert len(edits) > 0, "Expected at least one formatting edit for unindented body"

    # Verify that the edit targets line 2 (the echo statement)
    first_edit = edits[0]
    assert "range" in first_edit
    assert first_edit["range"]["start"]["line"] == 2


@pytest.mark.asyncio
async def test_document_formatting_already_formatted(
    initialized_lsp_client: LspClient,
):
    """Verify formatting an already formatted document returns empty edits or None."""
    uri = "file:///tmp/formatted_test.sh"
    # A single-line script or already clean script
    text = """#!/bin/bash
echo "clean"
"""
    await initialized_lsp_client.open_document(uri, "shellscript", text)
    await initialized_lsp_client.wait_for_diagnostics(uri)

    edits = await initialized_lsp_client.formatting(uri, tab_size=2, insert_spaces=True)
    assert edits is None or len(edits) == 0, (
        f"Expected no formatting edits for clean document, got: {edits}"
    )


@pytest.mark.asyncio
async def test_document_range_formatting(initialized_lsp_client: LspClient):
    """Verify range formatting targets the requested lines."""
    uri = "file:///tmp/range_format_test.sh"
    text = """#!/bin/bash
if true; then
echo "inside"
fi
echo "done"
"""
    await initialized_lsp_client.open_document(uri, "shellscript", text)
    await initialized_lsp_client.wait_for_diagnostics(uri)

    # Format just line 2
    edits = await initialized_lsp_client.range_formatting(
        uri, start_line=1, start_char=0, end_line=3, end_char=2
    )
    assert edits is not None, "Range formatting should return edits"
    assert len(edits) > 0, "Expected range formatting edits"


@pytest.mark.asyncio
async def test_document_formatting_parse_error_logs_without_notification(
    initialized_lsp_client: LspClient,
):
    """Formatting a file with a syntax error logs to output without failing or popping a notification."""
    uri = "file:///tmp/parse_error_format_test.sh"
    text = """#!/bin/bash
if true; then
echo "missing fi"
"""
    await initialized_lsp_client.open_document(uri, "shellscript", text)
    await initialized_lsp_client.wait_for_diagnostics(uri)

    before_count = len(initialized_lsp_client._all_notifications)
    edits = await initialized_lsp_client.formatting(uri, tab_size=2, insert_spaces=True)
    assert edits is None

    new_notifications = initialized_lsp_client._all_notifications[before_count:]
    assert not any(n.get("method") == "window/showMessage" for n in new_notifications)
    log_messages = [
        n.get("params", {})
        for n in new_notifications
        if n.get("method") == "window/logMessage"
    ]
    assert any("parse error at line" in msg.get("message", "") for msg in log_messages), (
        f"Expected parse error in window/logMessage, got: {log_messages}"
    )


@pytest.mark.asyncio
async def test_document_range_formatting_parse_error_logs_without_notification(
    initialized_lsp_client: LspClient,
):
    """Range formatting a statement with a syntax error logs to output without failing or popping a notification."""
    uri = "file:///tmp/parse_error_range_format_test.sh"
    text = """#!/bin/bash
echo "ok"
if true; then
  echo $(if true; then)
fi
"""
    await initialized_lsp_client.open_document(uri, "shellscript", text)
    await initialized_lsp_client.wait_for_diagnostics(uri)

    before_count = len(initialized_lsp_client._all_notifications)
    edits = await initialized_lsp_client.range_formatting(
        uri, start_line=2, start_char=0, end_line=4, end_char=2
    )
    assert edits is None

    new_notifications = initialized_lsp_client._all_notifications[before_count:]
    assert not any(n.get("method") == "window/showMessage" for n in new_notifications)
    log_messages = [
        n.get("params", {})
        for n in new_notifications
        if n.get("method") == "window/logMessage"
    ]
    assert any("parse error at line" in msg.get("message", "") for msg in log_messages), (
        f"Expected parse error in window/logMessage, got: {log_messages}"
    )
