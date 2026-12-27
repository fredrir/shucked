"""Tests for LSP inlay hints and the setting that turns them off."""

import asyncio

from tests.lsp.client import LspClient

URI = "file:///tmp/inlay_hints_test.sh"
TEXT = '#!/bin/bash\nexport ZCONF="$HOME/zsh"\n'
REFRESH = "workspace/inlayHint/refresh"


async def hint_labels(client: LspClient) -> list[str]:
    hints = await client.send_request(
        "textDocument/inlayHint",
        {
            "textDocument": {"uri": URI},
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 2, "character": 0}},
        },
    )
    return [hint["label"] for hint in hints or []]


async def set_inlay_hints(client: LspClient, enable: bool) -> None:
    await client.send_notification(
        "workspace/didChangeConfiguration",
        {"settings": {"shucked": {"inlayHints": {"enable": enable}}}},
    )


def refreshes(client: LspClient) -> int:
    return sum(message["method"] == REFRESH for message in client._all_notifications)


async def wait_for_refreshes(client: LspClient, count: int) -> None:
    async with asyncio.timeout(5):
        while refreshes(client) < count:
            await asyncio.sleep(0.01)


async def test_inlay_hints_can_be_disabled_at_startup(lsp_client_factory):
    client = await lsp_client_factory(initialization_options={"shucked": {"inlayHints": {"enable": False}}})
    await client.open_document(URI, text=TEXT)
    assert await hint_labels(client) == []


async def test_toggling_inlay_hints_refreshes_open_editors(lsp_client_factory):
    client = await lsp_client_factory(capabilities={"workspace": {"inlayHint": {"refreshSupport": True}}})
    await client.open_document(URI, text=TEXT)
    assert await hint_labels(client) == [": export"]

    await set_inlay_hints(client, False)
    await wait_for_refreshes(client, 1)
    assert await hint_labels(client) == []

    await set_inlay_hints(client, True)
    await wait_for_refreshes(client, 2)
    assert await hint_labels(client) == [": export"]


async def test_clients_without_refresh_support_are_not_asked_to_refresh(lsp_client_factory):
    client = await lsp_client_factory()
    await client.open_document(URI, text=TEXT)
    await set_inlay_hints(client, False)
    assert await hint_labels(client) == []
    assert refreshes(client) == 0
