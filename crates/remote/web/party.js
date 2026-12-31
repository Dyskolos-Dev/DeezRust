// The party, on the phone of its owner: the QR code for the guests, who is there, and the end.
import { h, icon, knock, toast } from './dom.js';
import { ask, send, status } from './link.js';
import { get } from './state.js';
import { t } from './texts.js';

let hooks = null;
/** The sheet of the party is the one shown: what it says is written again as it changes. */
let shown = null;
/** The QR code of the party `number`, drawn. */
let code = { number: null, picture: null };
let asked = null;

export const build = (handlers) => { hooks = handlers; };

/** The squares of a QR code, eight to a byte, row by row, as one shape. */
function draw(size, modules) {
  const SVG = 'http://www.w3.org/2000/svg';
  const dark = (x, y) => (modules[(y * size + x) >> 3] >> (7 - ((y * size + x) & 7))) & 1;
  let path = '';
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      if (!dark(x, y)) continue;
      const from = x;
      while (x < size && dark(x, y)) x++;
      path += `M${from} ${y}h${x - from}v1h${from - x}z`;
    }
  }
  const svg = document.createElementNS(SVG, 'svg');
  // The margin that readers count on.
  svg.setAttribute('viewBox', `-3 -3 ${size + 6} ${size + 6}`);
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-label', t('partyCodeLabel'));
  svg.setAttribute('shape-rendering', 'crispEdges');
  const shape = document.createElementNS(SVG, 'path');
  shape.setAttribute('d', path);
  svg.append(shape);
  return svg;
}

/** The code we asked for, in the clear; nothing when there is no party any more. */
export function receiveCode(message) {
  asked = null;
  if (!message) return;
  code = { number: message.number, picture: draw(message.size, message.modules) };
  render();
}

function wantCode(number) {
  if (code.number === number || asked === number) return;
  asked = send({ t: 'partyCode' }) ? number : null;
}

/** Opens the sheet of the party, or what it is as long as there is none. */
export function open() {
  shown = 'party';
  written = '';
  if (get('party')) return write();
  hooks.openSheet(t('party'),
    h('div', { class: 'party-offer' }, h('div', { class: 'party-glyph' }, icon('party')), h('h2', { text: t('party') }), h('p', { class: 'about', text: t('partyText') })),
    h('div', { class: 'buttons' }, h('button', { class: 'pill', text: t('partyStart'), onclick: start })));
}

async function start(event) {
  knock();
  event.target.disabled = true;
  const { done } = await ask({ t: 'party', on: true });
  if (done) return;
  hooks.closeSheet();
  toast(t('partyFailed'), 'alert');
}

function askEnd() {
  shown = null;
  hooks.openSheet(t('partyEndAsk'), h('h2', { text: t('partyEndAsk') }), h('p', { class: 'about', text: t('partyEndText') }),
    h('div', { class: 'buttons' },
      h('button', { class: 'pill quiet', text: t('cancel'), onclick: open }),
      h('button', { class: 'pill danger', text: t('partyEnd'), async onclick() {
        knock();
        hooks.closeSheet();
        const { done } = await ask({ t: 'party', on: false });
        toast(t(done ? 'partyEnded' : 'failed'), done ? 'check' : 'alert');
      } })));
}

function askSendAway(guest) {
  shown = null;
  hooks.openSheet(t('sendAwayAsk', guest.name), h('h2', { text: t('sendAwayAsk', guest.name) }), h('p', { class: 'about', text: t('sendAwayText') }),
    h('div', { class: 'buttons' },
      h('button', { class: 'pill quiet', text: t('cancel'), onclick: open }),
      h('button', { class: 'pill danger', text: t('sendAway'), async onclick() {
        knock();
        const { done } = await ask({ t: 'sendAway', guest: guest.id });
        open();
        toast(done ? t('sentAway', guest.name) : t('failed'), done ? 'check' : 'alert');
      } })));
}

let written = '';
let people = null;

function guestRow(guest) {
  return h('li', { class: guest.here ? '' : 'gone' }, h('span', { class: 'initial', 'aria-hidden': 'true', text: [...guest.name][0]?.toUpperCase() }),
    h('span', { class: 'line', text: guest.name }), !guest.here && h('small', { text: t('away') }),
    h('button', { class: 'text-button', text: t('sendAway'), 'aria-label': t('sendAwayAsk', guest.name), onclick: () => askSendAway(guest) }));
}

/** Writes the sheet: whole when the party or its code is another, else only who is there. */
function write() {
  const { number, guests } = get('party');
  wantCode(number);
  const picture = code.number === number ? code.picture : null;
  const key = `${number} ${Boolean(picture)}`;
  const list = guests.length ? guests.map(guestRow) : [h('li', { class: 'nobody', text: t('noGuest') })];
  const here = guests.filter((guest) => guest.here).length;
  if (key === written && people?.list.isConnected) {
    people.list.replaceChildren(...list);
    people.count.textContent = here || '';
    return;
  }
  written = key;
  people = { list: h('ul', { class: 'guests' }, list), count: h('span', { class: 'count', text: here || '' }) };
  hooks.openSheet(t('party'),
    h('div', { class: 'party' },
      h('div', { class: 'party-code' }, h('div', { class: 'label' }, icon('party'), h('span', { text: t('partyScan') })),
        h('div', { class: 'plate' }, picture ?? h('i', { class: 'spinner' })), h('p', { text: t('partyNote') })),
      h('div', { class: 'party-people' }, h('div', { class: 'section-head' }, h('h2', {}, t('guests'), people.count)), people.list,
        h('div', { class: 'buttons' }, h('button', { class: 'pill quiet danger-text', text: t('partyEnd'), onclick: askEnd })))));
}

/** After each change of the state. */
export function render() {
  if (!shown) return;
  if (!hooks.isOpen()) { shown = null; return; }
  if (get('party')) { if (status === 'on') write(); return; }
  // Ended from the computer.
  if (written) hooks.closeSheet();
}
