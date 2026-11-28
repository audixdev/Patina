// Trivial test extension written against the public VS Code API.
const vscode = require('vscode');

function activate(context) {
  context.subscriptions.push(
    vscode.commands.registerCommand('helloPatina.sayHello', async (name) => {
      // Calls back into the Rust core twice: a core-owned command and a UI request.
      const coreVersion = await vscode.commands.executeCommand('patina.core.version');
      const picked = await vscode.window.showInformationMessage(
        `Hello ${name || 'world'} from an extension (core ${coreVersion}, API ${vscode.version})`,
        'Nice',
        'Meh'
      );
      // Touch an API the shim does not have, to exercise unsupported-API reporting.
      void vscode.languages;
      return { greeted: name || 'world', picked, telemetry: vscode.env.isTelemetryEnabled };
    }),
    vscode.commands.registerCommand('helloPatina.echo', (x) => x)
  );
}

function deactivate() {}

module.exports = { activate, deactivate };
