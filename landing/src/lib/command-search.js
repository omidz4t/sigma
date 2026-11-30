function normalize(text) {
  const offsets = [];
  let value = '';
  let offset = 0;
  for (const character of text) {
    if (!/[\s\p{Dash_Punctuation}]/u.test(character)) {
      const lower = character.toLowerCase();
      value += lower;
      for (let index = 0; index < lower.length; index++) {
        offsets.push({ start: offset, end: offset + character.length });
      }
    }
    offset += character.length;
  }
  return { value, offsets };
}

export function commandQuery(text) {
  return normalize(text).value;
}

// Match a command fragment by edit distance, including adjacent transpositions.
function fuzzyRange(name, query) {
  const maxEdits = query.length < 4 ? 0 : query.length < 8 ? 1 : 2;
  if (!maxEdits || query.length > name.length + maxEdits) return null;
  let previous = Array.from({ length: name.length + 1 }, (_, start) => ({ edits: 0, start }));
  let beforePrevious = previous;
  for (let row = 1; row <= query.length; row++) {
    const current = [{ edits: row, start: 0 }];
    for (let col = 1; col <= name.length; col++) {
      const equal = query[row - 1] === name[col - 1];
      const diagonal = previous[col - 1];
      let best = { edits: diagonal.edits + Number(!equal), start: diagonal.start };
      const choose = (cell, cost) => {
        if (cell.edits + cost < best.edits) best = { edits: cell.edits + cost, start: cell.start };
      };
      if (row > 1 && col > 1 && query[row - 1] === name[col - 2] && query[row - 2] === name[col - 1]) {
        choose(beforePrevious[col - 2], 1);
      }
      choose(previous[col], 1);
      choose(current[col - 1], 1);
      current.push(best);
    }
    beforePrevious = previous;
    previous = current;
  }
  let best = null;
  for (let end = 1; end < previous.length; end++) {
    const { edits, start } = previous[end];
    if (edits > maxEdits || start === end) continue;
    const score = edits * 10 + (start === 0 ? 0 : 1) + Math.abs(end - start - query.length);
    if (!best || score < best.score) best = { start, end, score };
  }
  return best;
}

function match(text, query, allowTypos = false) {
  const { value, offsets } = normalize(text);
  const index = value.indexOf(query);
  const range = index >= 0
    ? { start: index, end: index + query.length, score: value === query ? 0 : index === 0 ? 1 : 2 }
    : allowTypos ? fuzzyRange(value, query) : null;
  return range && {
    start: offsets[range.start].start,
    end: offsets[range.end - 1].end,
    score: range.score,
  };
}

function excerpt(text, range) {
  const start = Math.max(0, range.start - 14);
  const end = Math.min(text.length, range.end + 20);
  return [
    (start ? '…' : '') + text.slice(start, range.start),
    text.slice(range.start, range.end),
    text.slice(range.end, end) + (end < text.length ? '…' : ''),
  ];
}

export function highlightParts(text, range) {
  return range
    ? [text.slice(0, range.start), text.slice(range.start, range.end), text.slice(range.end)]
    : [text, '', ''];
}

export function searchCommandGroups(groups, query, translate) {
  return groups.map(group => {
    const title = translate(group.title);
    const titleMatch = query ? match(title, query) : null;
    const commands = group.commands.flatMap(command => {
      if (!query) return [{ ...command, nameMatch: null, descriptionMatch: null, score: 0 }];
      const nameMatch = match(command.name, query, true);
      if (nameMatch || titleMatch) {
        return [{ ...command, nameMatch, descriptionMatch: null, score: nameMatch?.score ?? 30 }];
      }
      const description = translate(command.description);
      const descriptionMatch = match(description, query);
      return descriptionMatch
        ? [{ ...command, nameMatch: null, descriptionMatch: excerpt(description, descriptionMatch), score: 40 }]
        : [];
    }).sort((first, second) => first.score - second.score);
    return { ...group, titleParts: highlightParts(title, titleMatch), commands };
  }).filter(group => group.commands.length)
    .sort((first, second) => first.commands[0].score - second.commands[0].score);
}
