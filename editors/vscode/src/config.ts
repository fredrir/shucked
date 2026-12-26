import * as vscode from "vscode";
import { ClientManager } from "./client";

export function registerConfigWatcher(
  context: vscode.ExtensionContext,
  clientManager: ClientManager,
  outputChannel: vscode.LogOutputChannel,
): void {
  context.subscriptions.push(
    vscode.workspace.onDidChangeConfiguration(async (event) => {
      if (event.affectsConfiguration("shucked")) { await clientManager.synchronizeConfiguration(); }
      if (
        event.affectsConfiguration("shucked.server.path") ||
        event.affectsConfiguration("shucked.server.extraArgs")
      ) {
        outputChannel.info(
          "Configuration change detected for 'shucked.server'. Restarting language server...",
        );
        await clientManager.restart();
      } else if (
        event.affectsConfiguration("shucked.trace.logLevel") ||
        event.affectsConfiguration("shucked.trace.logFile")
      ) {
        outputChannel.info(
          "Configuration change detected for 'shucked.trace'. Restarting language server...",
        );
        await clientManager.restart();
      }
    }),
  );
}
