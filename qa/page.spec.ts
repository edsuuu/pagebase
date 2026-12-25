// A página de site/ e o design system em seis larguras, nos dois temas, com e sem movimento, e nos tamanhos entre elas.
// PRINTS=<pasta> grava os prints, só no Chromium. WIDE_FONT=<família> troca a letra da página por outra mais larga.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Page } from '@playwright/test';

const root = join(import.meta.dirname, '..');
const site = 'http://pagebase.test/site/index.html';
const system = 'http://pagebase.test/docs/design-system.html';
const sizes = [[320, 568], [375, 812], [768, 1024], [1024, 768], [1440, 900], [1920, 1080]];
// Entre um desenho e outro: celular deitado, janela dividida e os dois lados de cada limite do CSS.
const betweenSizes = [[600, 900], [667, 375], [767, 1024], [844, 390], [932, 430], [1023, 768], [1280, 720], [1343, 800], [1344, 800], [1759, 990], [1760, 990]];
const wideFont = process.env.WIDE_FONT;
const pace = 400;

type Theme = 'light' | 'dark';
type Motion = 'no-preference' | 'reduce';

let problems: string[];

test.beforeEach(async ({ page, context }) => {
    problems = [];
    page.on('pageerror', (error) => problems.push(`erro na página: ${error.message}`));
    page.on('console', (message) => message.type() === 'error' && problems.push(`erro no console: ${message.text()}`));

    // Os arquivos saem direto do disco: sem servidor, sem porta e sem rede.
    await context.route(/^https?:/, (route) => {
        const { hostname, pathname } = new URL(route.request().url());

        if (hostname !== 'pagebase.test') {
            problems.push(`pedido para fora: ${hostname}`);

            return route.abort();
        }

        if (!existsSync(join(root, pathname))) {
            problems.push(`arquivo que não existe: ${pathname}`);

            return route.abort();
        }

        if (wideFont && pathname.endsWith('styles.css')) {
            return route.fulfill({ contentType: 'text/css', body: readFileSync(join(root, pathname), 'utf8').replace('--font: "IBM Plex Mono"', `--font: "${wideFont}"`) });
        }

        return route.fulfill({ path: join(root, pathname) });
    });
});

test.afterEach(() => expect(problems).toEqual([]));

async function open(page: Page, url: string, [width, height]: number[], colorScheme: Theme = 'light', reducedMotion: Motion = 'reduce') {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ colorScheme, reducedMotion });
    await page.goto(url);
    await page.evaluate(() => document.fonts.ready.then(() => undefined));
}

async function print(page: Page, browserName: string, name: string, fullPage = false) {
    if (process.env.PRINTS && browserName === 'chromium') {
        await page.screenshot({ path: join(process.env.PRINTS, `${name}.jpg`), type: 'jpeg', quality: 80, fullPage });
    }
}

// Roda dentro da página e devolve o que está errado nela.
async function inspect({ isReduced, isPlex }: { isReduced: boolean, isPlex: boolean }) {
    const found = new Set<string>();
    const describe = (node: Element) => `${node.tagName.toLowerCase()} "${(node.textContent ?? '').trim().replace(/\s+/g, ' ').slice(0, 40)}"`;
    const animations = document.getAnimations();

    if (isReduced && animations.length) {
        found.add(`movimento com prefers-reduced-motion: ${animations.length} animações`);
    }

    animations.forEach((animation) => animation.finish());

    for (const image of document.images) {
        image.loading = 'eager';
        await image.decode().catch(() => {});

        if (!image.naturalWidth) {
            found.add(`imagem quebrada: ${image.currentSrc}`);
        }
    }

    if (isPlex && ![...document.fonts].some(({ family, status }) => family.includes('IBM Plex Mono') && status === 'loaded')) {
        found.add('fonte não carregou: IBM Plex Mono');
    }

    if (document.documentElement.scrollWidth > document.documentElement.clientWidth) {
        found.add(`rolagem lateral: ${document.documentElement.scrollWidth} px`);
    }

    const ancestors = (node: Element | null): Element[] => (node ? [node, ...ancestors(node.parentElement)] : []);
    const isShown = (node: Element) => !node.closest('.skip') && node.checkVisibility({ visibilityProperty: true, opacityProperty: true });
    // O rolo da árvore e a régua de traços passam da janela de propósito: conta só o que está dentro dela.
    const clipper = (node: Element) => node.closest('.window, .dashes');

    type Line = { owner: Element, text: Node, left: number, top: number, right: number, bottom: number };
    const lines: Line[] = [];
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);

    while (walker.nextNode()) {
        const text = walker.currentNode as Text;
        const owner = text.parentElement!;

        if (!text.data.trim() || !isShown(owner) || owner.closest('script, video')) {
            continue;
        }

        const clip = clipper(owner)?.getBoundingClientRect();

        if (clip && (owner.getBoundingClientRect().bottom <= clip.top + 1 || owner.getBoundingClientRect().top >= clip.bottom - 1)) {
            continue;
        }

        const holder = ancestors(owner).find((each) => getComputedStyle(each).display !== 'inline')!.getBoundingClientRect();
        const range = document.createRange();
        range.selectNodeContents(text);
        const rects = [...range.getClientRects()].filter(({ width, height }) => width >= 1 && height >= 1);

        // Endereço comprido pode quebrar em qualquer letra; palavra comum e opção (-9), não.
        for (const { 0: word, index } of rects.length > 1 ? text.data.matchAll(/(?<!\S)(?:[\p{L}\p{N}]{2,20}(?!\S)|--?\w+)/gu) : []) {
            range.setStart(text, index);
            range.setEnd(text, index + word.length);

            if (new Set([...range.getClientRects()].filter(({ width }) => width >= 1).map(({ top }) => Math.round(top))).size > 1) {
                found.add(`palavra partida: ${word}`);
            }
        }

        for (const { left, top, right, bottom } of rects) {
            // No WebKit, o espaço do fim da linha de código fica pendurado para fora da caixa.
            const hanging = owner.closest('pre') ? 10 : 1;

            if (!owner.closest('.dashes') && (left < -1 || right > innerWidth + 1)) {
                found.add(`texto fora da tela: ${describe(owner)}`);
            }

            if (!owner.closest('.dashes') && (left < holder.left - 1 || right > holder.right + hanging)) {
                found.add(`texto vaza da caixa: ${describe(owner)}`);
            }

            // A linha da pauta tem 24 px e a janela é múltipla dela: nenhuma linha aparece pela metade.
            if (clip && !owner.closest('.dashes') && (top + bottom) / 2 > clip.top && (top + bottom) / 2 < clip.bottom && (top < clip.top - 1 || bottom > clip.bottom + 1)) {
                found.add(`linha cortada na janela: ${describe(owner)}`);
            }

            // O retângulo da linha inclui a folga da fonte: só conta letra em cima de letra.
            const slack = (bottom - top) / 4;
            lines.push({ owner, text, left, top: top + slack, right, bottom: bottom - slack });
        }
    }

    lines.sort((first, second) => first.top - second.top).forEach((line, position) => {
        for (const other of lines.slice(position + 1)) {
            if (other.top >= line.bottom) {
                break;
            }

            if (other.text !== line.text && other.left < line.right - 1 && line.left < other.right - 1) {
                found.add(`texto sobreposto: ${describe(line.owner)} e ${describe(other.owner)}`);
            }
        }
    });

    const targets: Element[] = [];

    for (const control of document.querySelectorAll('a[href]:not(video a), button, video, summary, input')) {
        if (!isShown(control)) {
            continue;
        }

        targets.push(control);
        const { width, height } = control.getBoundingClientRect();
        // Link no meio de uma frase tem a altura da linha: é a exceção "inline" da WCAG 2.5.8.
        const isInSentence = getComputedStyle(control).display === 'inline';
        const minimum = innerWidth < 768 ? 44 : 24;

        if (!isInSentence && (width < 24 || height < minimum - 0.01)) {
            found.add(`alvo menor que ${minimum} px: ${describe(control)} ${Math.round(width)}x${Math.round(height)}`);
        }
    }

    for (const target of [...targets, ...new Set(lines.map(({ owner }) => owner))]) {
        if (target.closest('.dashes')) {
            continue;
        }

        target.scrollIntoView({ block: 'center', behavior: 'instant' });
        const { left, top, right, bottom } = target.getClientRects()[0];
        const above = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);

        if (!above || !(target.contains(above) || above.contains(target))) {
            found.add(`coberto: ${describe(target)} por ${above ? describe(above) : 'nada'}`);
        }
    }

    // scrollIntoView também rola a janela da árvore; ela volta ao lugar.
    document.querySelectorAll('.window').forEach((window) => { window.scrollTop = 0; });
    scrollTo({ top: 0, behavior: 'instant' });

    const luminance = (color: string) => {
        const [red, green, blue] = color.match(/[\d.]+/g)!.slice(0, 3).map((value) => Number(value) / 255).map((value) => (value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4));

        return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    };
    const contrast = (first: string, second: string) => {
        const [low, high] = [luminance(first), luminance(second)].sort((one, other) => one - other);

        return (high + 0.05) / (low + 0.05);
    };
    // Texto solto cai nas duas faixas do papel: vale a pior.
    const probe = document.body.appendChild(document.createElement('i'));
    const token = (name: string) => {
        probe.style.color = `var(${name})`;

        return getComputedStyle(probe).color;
    };
    const paper = [token('--background'), token('--band')];

    for (const owner of new Set(lines.map((line) => line.owner))) {
        const solid = ancestors(owner).filter((each) => each !== document.body && !each.matches('html')).map((each) => getComputedStyle(each).backgroundColor).find((each) => each !== 'rgba(0, 0, 0, 0)');
        const ratio = Math.min(...(solid ? [solid] : paper).map((each) => contrast(getComputedStyle(owner).color, each)));

        if (ratio < 4.5) {
            found.add(`contraste ${ratio.toFixed(2)}: ${describe(owner)}`);
        }
    }

    // Barra, fio e borda carregam informação: 3:1.
    for (const [ink, background] of [['--bar', '--band'], ['--text-soft', '--background'], ['--text-soft', '--band'], ['--text', '--background'], ['--accent', '--background'], ['--accent', '--band']]) {
        const ratio = contrast(token(ink), token(background));

        if (ratio < 3) {
            found.add(`traço ${ink} sobre ${background}: ${ratio.toFixed(2)}`);
        }
    }

    probe.remove();

    return [...found];
}

for (const [name, url] of [['page', site], ['design-system', system]]) {
    for (const size of sizes) {
        for (const theme of ['light', 'dark'] as const) {
            for (const motion of ['no-preference', 'reduce'] as const) {
                test(`${name}, ${size[0]} px, ${theme}, movimento ${motion}`, async ({ page, browserName }) => {
                    await open(page, url, size, theme, motion);
                    expect(await page.evaluate(inspect, { isReduced: motion === 'reduce', isPlex: !wideFont })).toEqual([]);

                    if (motion === 'reduce') {
                        name === 'page' && await print(page, browserName, `fold-${size[0]}-${theme}`);
                        await print(page, browserName, `${name}-${size[0]}-${theme}`, true);
                    }
                });
            }
        }
    }

    for (const size of betweenSizes) {
        test(`${name}, entre um desenho e outro, em ${size.join('x')}`, async ({ page }) => {
            await open(page, url, size);
            expect(await page.evaluate(inspect, { isReduced: true, isPlex: !wideFont })).toEqual([]);
        });
    }
}

for (const size of [...sizes, ...betweenSizes]) {
    test(`a dobra é a listagem em ${size.join('x')}: letra pequena, papel de ponta a ponta e fio na linha lida`, async ({ page }) => {
        await open(page, site, size);
        const [width] = size;
        const fold = await page.evaluate(() => {
            const box = (node: Element) => node.getBoundingClientRect().toJSON();
            const levels = [...document.querySelectorAll('.level')];

            return {
                letters: [...document.querySelectorAll('h1, h2, h3')].map((node) => parseFloat(getComputedStyle(node).fontSize)),
                paper: [...document.querySelectorAll('.paper')].map((node) => (node as HTMLElement).offsetWidth),
                levels: levels.map(box),
                labels: levels.map((level) => box(level.querySelector('.label')!)),
                rows: levels.map((level) => box(level.querySelector('.read')!)),
                feed: levels.map((level) => (box(level.querySelector('.window')!).top - box(level).top) % 24),
            };
        });
        expect(fold.letters[0]).toBe(16);
        expect(Math.max(...fold.letters)).toBe(28);
        expect(new Set(fold.paper)).toEqual(new Set([width]));

        for (const [order, next] of fold.labels.slice(1).entries()) {
            if (width >= 1024) {
                expect((next.top + next.bottom) / 2).toBeCloseTo((fold.rows[order].top + fold.rows[order].bottom) / 2, 0);
                expect(next.left).toBeGreaterThan(fold.rows[order].right);
            } else {
                expect(next.top - fold.levels[order].bottom).toBeCloseTo(24, 0);
            }
        }
    });
}

test('em 1440 px a escada inteira e o picote cabem na primeira dobra', async ({ page }) => {
    await open(page, site, [1440, 900]);
    expect(await page.locator('#busca').evaluate((sheet) => sheet.getBoundingClientRect().bottom)).toBeLessThanOrEqual(900);
});

test('a busca lê uma folha a cada 400 ms, da raiz para a folha', async ({ page, browserName }) => {
    await page.clock.install();
    await open(page, site, [1440, 900], 'light', 'no-preference');
    const states = () => page.locator('.level').evaluateAll((levels) => levels.map((level) => (level as HTMLElement).dataset.state));
    expect(await states()).toEqual(['read', 'read', 'read']);
    const height = () => page.locator('.query').evaluate((node) => (node as HTMLElement).offsetHeight);
    const settled = await height();

    await page.locator('#position').focus();
    await page.keyboard.press('Home');
    await expect(page.locator('#key')).toHaveText('arruela-0007');
    await expect(page.locator('#query')).toContainText("BETWEEN\n     ...> 'arruela-0007 '");
    expect(await states()).toEqual(['queued', 'queued', 'queued']);
    await expect(page.locator('#total')).toHaveText('Lendo da raiz para a folha.');
    expect(await height()).toBe(settled);
    await page.clock.runFor(pace);
    expect(await states()).toEqual(['read', 'queued', 'queued']);
    await page.clock.runFor(pace);
    expect(await states()).toEqual(['read', 'read', 'queued']);
    await expect(page.locator('.level small').nth(2)).toHaveText('na fila');
    await page.evaluate(() => document.getAnimations().forEach((animation) => animation.finish()));
    await print(page, browserName, 'search-1440-light');
    await page.clock.runFor(pace);
    expect(await states()).toEqual(['read', 'read', 'read']);
    await expect(page.locator('#total')).toHaveText('Páginas lidas: 4, 57, 8. São 3, de 62 do índice.');
    await expect(page.locator('#query')).toContainText('\n id\n----\n  7\n(1 linha)');
    await expect(page.locator('.roll .read')).toHaveText(['menor chave p. 57', 'menor chave p. 8', 'arruela-0007']);
});

test('chave nova no meio da busca recomeça da raiz, e Repetir não muda a chave', async ({ page }) => {
    await page.clock.install();
    await open(page, site, [1440, 900], 'light', 'no-preference');
    const slider = page.locator('#position');
    await slider.focus();
    await page.keyboard.press('ArrowRight');
    await page.clock.runFor(pace * 2);
    await page.keyboard.press('End');
    await expect(page.locator('.level[data-state="queued"]')).toHaveCount(3);
    await page.clock.runFor(pace * 3);
    await expect(slider).toHaveAttribute('aria-valuetext', 'rolamento-0895');
    await expect(page.locator('.roll .read').last()).toHaveText('rolamento-0895');
    await page.locator('#again').press('Enter');
    await expect(page.locator('.level[data-state="queued"]')).toHaveCount(3);
    await page.clock.runFor(pace * 3);
    await expect(page.locator('.level[data-state="read"]')).toHaveCount(3);
    await expect(page.locator('#key')).toHaveText('rolamento-0895');
});

test('as 900 chaves levam da raiz à folha certa, sem mudar a altura de nada', async ({ page }) => {
    for (const size of [[375, 812], [1440, 900]]) {
        await open(page, site, size);
        const wrong = await page.evaluate(() => {
            const slider = document.querySelector<HTMLInputElement>('#position')!;
            const query = document.querySelector<HTMLElement>('.query')!;
            const height = query.offsetHeight;
            const wrong: string[] = [];

            for (let position = 1; position <= 900; position++) {
                slider.value = String(position);
                slider.dispatchEvent(new Event('input'));
                const key = document.querySelector('#key')!.textContent!;
                const [root, inner, leaf] = [...document.querySelectorAll<HTMLElement>('.roll .read')];
                const isLinked = root.dataset.child === inner.parentElement!.dataset.page && inner.dataset.child === leaf.parentElement!.dataset.page;
                const answer = document.querySelector('#query')!.textContent!;

                if (!isLinked || leaf.textContent !== key || !answer.includes(` ${Number(key.split('-')[1])}\n(1 linha)`) || query.offsetHeight !== height) {
                    wrong.push(key);
                }
            }

            return wrong;
        });
        expect(wrong).toEqual([]);
    }
});

test('a moldura fica em cima da folha lida', async ({ page }) => {
    for (const size of sizes) {
        await open(page, site, size);

        for (const position of [1, 200, 447, 900]) {
            const isOver = await page.evaluate((value) => {
                const slider = document.querySelector<HTMLInputElement>('#position')!;
                slider.value = String(value);
                slider.dispatchEvent(new Event('input'));
                const track = slider.getBoundingClientRect();
                const bar = document.querySelector('#bars .read')!.getBoundingClientRect();
                const middle = track.left + 16 + (track.width - 32) * (value - 1) / 899;

                return middle >= bar.left - 2 && middle <= bar.right + 2;
            }, position);
            expect(isOver, `${size[0]} px, posição ${position}`).toBe(true);
        }
    }
});

test('o número na margem acompanha a folha e leva até ela', async ({ page }) => {
    await open(page, site, [1440, 900]);
    const rail = page.getByRole('navigation', { name: 'Folhas da listagem' });
    await expect(rail.locator('[aria-current]')).toHaveText('1 Busca no índice');

    for (const [index, id] of ['busca', 'queda', 'sql', 'provas', 'comecar'].entries()) {
        const link = rail.getByRole('link').nth(index);
        await link.focus();
        await page.keyboard.press('Enter');
        await expect(link).toHaveAttribute('aria-current', 'true');
        await expect(rail.locator('[aria-current]')).toHaveCount(1);
        await expect(page.locator(`#${id} .title p, #${id} .masthead p`)).toHaveText(`Folha ${index + 1} de 5`);
    }
});

test('foco visível em todo link e botão, e o atalho leva ao conteúdo', async ({ page }) => {
    await open(page, site, [1440, 900]);

    for (const control of await page.locator('a[href]:not(video a):not(.skip), button, summary').all()) {
        // O Tab do WebKit no macOS pula link; o foco vindo do teclado é o mesmo.
        await page.keyboard.press('Shift');
        await control.focus();
        await expect(control).toHaveCSS('outline-style', 'solid');
        await expect(control).toHaveCSS('outline-width', '2px');
    }

    await page.locator('.skip').focus();
    await expect(page.locator('.skip')).toBeInViewport({ ratio: 1 });
    await page.keyboard.press('Enter');
    await expect(page.locator('main')).toBeFocused();
});

test('a consulta tem sempre uma condição por linha', async ({ page }) => {
    test.skip(Boolean(wideFont), 'a conta é da letra da página');

    for (const size of [...sizes, ...betweenSizes]) {
        await open(page, site, size);
        const lines = await page.locator('#query b').evaluate((node) => {
            const range = document.createRange();
            range.selectNodeContents(node);

            return new Set([...range.getClientRects()].filter(({ width }) => width > 1).map(({ top }) => Math.round(top))).size;
        });
        expect(lines, size.join('x')).toBe(4);
    }
});

test('a transcrição abre inteira no celular, sem rolar de lado', async ({ page }) => {
    await open(page, site, [320, 568]);
    await page.getByText('Transcrição do vídeo').click();
    const transcript = page.getByRole('region', { name: 'Transcrição do vídeo' });
    await expect(transcript).toBeVisible();
    expect(await transcript.evaluate((node) => node.scrollWidth - node.clientWidth)).toBe(0);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
});

test('no celular a sessão vem em texto; no computador, no print', async ({ page }) => {
    await open(page, site, [375, 812]);
    await expect(page.locator('.typed').filter({ visible: true })).toHaveCount(2);
    await expect(page.locator('.print').filter({ visible: true })).toHaveCount(0);
    await open(page, site, [768, 1024]);
    await expect(page.locator('.typed').filter({ visible: true })).toHaveCount(0);
    await expect(page.locator('.print').filter({ visible: true })).toHaveCount(2);
});

test('cada ponto impresso é uma queda', async ({ page }) => {
    await open(page, site, [1440, 900]);
    const counts = await page.locator('.dots').evaluateAll((rows) => rows.map((row) => row.textContent!.replaceAll(' ', '').length));
    expect(counts).toEqual([229, 146, 20]);
});

test('os dois arquivos de vídeo existem', async ({ page }) => {
    await open(page, site, [1440, 900]);
    const answers = await page.locator('video source').evaluateAll((sources) => Promise.all(sources.map(async (source) => (await fetch((source as HTMLSourceElement).src)).status)));
    expect(answers).toEqual([200, 200]);
});

test('os links de dentro existem', async ({ page }) => {
    await open(page, site, [1440, 900]);
    expect(await page.locator('a[href^="#"]').evaluateAll((links) => links.map((link) => link.getAttribute('href')!).filter((target) => !document.querySelector(target)))).toEqual([]);
    const files = await page.locator('a[href^="media/"], a[href^="fonts/"]').evaluateAll((links) => links.map((link) => link.getAttribute('href')!));
    expect(files.filter((file) => !existsSync(join(root, 'site', file)))).toEqual([]);
});

test.describe('sem JavaScript', () => {
    test.use({ javaScriptEnabled: false, viewport: { width: 1440, height: 900 } });

    test('a leitura de parafuso-0423 já vem impressa e nenhum controle morto', async ({ page }) => {
        await page.goto(site);
        await expect(page.locator('button, input').filter({ visible: true })).toHaveCount(0);
        await expect(page.locator('#total')).toHaveText('Páginas lidas: 4, 97, 76. São 3, de 62 do índice.');
        await expect(page.locator('.roll .read').last()).toHaveText('parafuso-0423');
        await expect(page.locator('.roll .read').last()).toBeInViewport();
    });
});
