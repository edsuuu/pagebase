// Sem JavaScript a página já vem com a leitura de parafuso-0423 impressa.
const levels = [...document.querySelectorAll('.level')];
const keys = [...levels[2].querySelectorAll('li:not(.edge)')];
const leaves = [...levels[2].querySelectorAll('.page')];
const bars = [...document.querySelectorAll('#bars i')];
const slider = document.getElementById('position');
const again = document.getElementById('again');
const total = document.getElementById('total');
const [command, answer] = document.getElementById('query').childNodes;
const pageCount = document.querySelectorAll('.page').length;
const rows = new Map(levels.flatMap((level) => [...level.querySelectorAll('li')].map((row, order) => [row, order])));
const stillness = matchMedia('(prefers-reduced-motion: reduce)');
// Uma folha a cada 400 ms. O fio até a próxima se traça nos primeiros 200, em styles.css.
const pace = 400;
let timers = [];

// Da folha para a raiz: cada página é o filho de uma linha do nível de cima.
function pathTo(key) {
    const path = [key];

    while (path.length < levels.length) {
        path.unshift(document.querySelector(`[data-child="${path[0].parentElement.dataset.page}"]`));
    }

    return path;
}

function readLevel(path, order) {
    const level = levels[order];
    const row = path[order];
    const { page, fill } = row.parentElement.dataset;

    level.querySelector('.read')?.classList.remove('read');
    row.classList.add('read');
    level.querySelector('.roll').style.setProperty('--feed', rows.get(row));
    level.querySelector('.number').textContent = `p. ${page}`;
    level.querySelector('small').textContent = `${row.parentElement.children.length - 1} ${order < 2 ? 'filhos' : 'chaves'}, ${fill}% ocupada`;
    level.querySelector('.gauge').style.setProperty('--fill', `${fill}%`);
    level.dataset.state = 'read';
    levels[order + 1]?.setAttribute('data-linked', '');

    if (order === levels.length - 1) {
        const id = String(Number(row.textContent.split('-')[1]));
        const width = Math.max(id.length, 2);
        answer.textContent = `\n id\n${'-'.repeat(width + 2)}\n ${id.padStart(width)}\n(1 linha)`;
        total.textContent = `Páginas lidas: ${path.map((each) => each.parentElement.dataset.page).join(', ')}. São ${path.length}, de ${pageCount} do índice.`;
    }
}

function search() {
    const key = keys[slider.value - 1];
    const path = pathTo(key);
    const name = key.textContent;

    timers.forEach(clearTimeout);
    timers = [];
    command.textContent = `pagebase> SELECT id FROM estoque\n     ...> WHERE ficha BETWEEN\n     ...> '${name} '\n     ...> AND '${name}!';`;
    document.getElementById('key').textContent = name;
    slider.setAttribute('aria-valuetext', name);
    document.querySelector('#bars .read').classList.remove('read');
    bars[leaves.indexOf(key.parentElement)].classList.add('read');

    if (stillness.matches) {
        levels.forEach((_, order) => readLevel(path, order));

        return;
    }

    levels.forEach((level) => {
        level.dataset.state = 'queued';
        level.removeAttribute('data-linked');
        level.querySelector('small').textContent = 'na fila';
    });
    // O espaço da resposta fica reservado, para nada pular quando ela chega.
    answer.textContent = '\n \n \n \n ';
    total.textContent = 'Lendo da raiz para a folha.';
    // Sem isto o navegador junta os dois estados e o fio não se traça.
    document.body.getBoundingClientRect();
    levels[0].setAttribute('data-linked', '');
    timers = levels.map((_, order) => setTimeout(readLevel, (order + 1) * pace, path, order));
}

// O número da folha que está na altura dos olhos fica invertido na margem.
const spy = new IntersectionObserver((entries) => {
    const current = entries.find(({ isIntersecting }) => isIntersecting)?.target;

    if (!current) {
        return;
    }

    document.querySelector('.rail [aria-current]').removeAttribute('aria-current');
    document.querySelector(`.rail [href="#${current.id}"]`).setAttribute('aria-current', 'true');
}, { rootMargin: '-34% 0px -66% 0px' });
document.querySelectorAll('.sheet').forEach((sheet) => spy.observe(sheet));

if (matchMedia('(prefers-color-scheme: dark)').matches) {
    document.querySelector('video').poster = 'media/print-recovery-dark.png';
}

// O navegador pode devolver o controle onde a pessoa deixou: a página começa sempre na chave impressa.
slider.value = slider.defaultValue;
slider.setAttribute('aria-valuetext', document.getElementById('key').textContent);
slider.hidden = false;
again.hidden = false;
slider.addEventListener('input', search);
again.addEventListener('click', search);
