import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { defineConfig } from '@playwright/test';

// No macOS o Firefox não abre se não puder criar a pasta dele em ~/Library: aqui ele usa esta, apagada no fim da rodada.
const firefoxHome = join(import.meta.dirname, '.firefox');
mkdirSync(firefoxHome, { recursive: true });

export default defineConfig({
    testMatch: 'page.spec.ts',
    outputDir: 'results',
    globalTeardown: './clean-firefox-home.ts',
    fullyParallel: true,
    forbidOnly: Boolean(process.env.CI),
    workers: 1,
    reporter: 'list',
    use: { locale: 'pt-BR' },
    projects: [
        { name: 'chromium', use: { browserName: 'chromium' } },
        { name: 'firefox', use: { browserName: 'firefox', launchOptions: { env: { ...process.env, CFFIXED_USER_HOME: firefoxHome } } } },
        { name: 'webkit', use: { browserName: 'webkit' } },
    ],
});
