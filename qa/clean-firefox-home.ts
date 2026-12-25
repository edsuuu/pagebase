// O macOS cria Library, Downloads e Documents com a regra "deny delete", que impede até o rm -rf do clone.
import { execFileSync } from 'node:child_process';
import { rmSync } from 'node:fs';
import { join } from 'node:path';

export default function cleanFirefoxHome() {
    const firefoxHome = join(import.meta.dirname, '.firefox');

    if (process.platform === 'darwin') {
        execFileSync('/bin/chmod', ['-RN', firefoxHome]);
    }

    rmSync(firefoxHome, { recursive: true, force: true });
}
