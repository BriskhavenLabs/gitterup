// Filter in place so checked boxes still submit when their rows are hidden.
const search = document.querySelector('#search')
const rows = Array.from(document.querySelectorAll('#projects input[type=checkbox]'))
const selectedOnly = document.querySelector('#selected-only')
const list = document.querySelector('#projects')

function update() {
  const query = search.value.trim().toLowerCase()
  let selected = 0
  let shown = 0
  for (const row of rows) {
    if (row.checked) selected++
    const label = row.parentElement
    label.hidden = (selectedOnly.checked && !row.checked) ||
      !label.textContent.toLowerCase().includes(query)
    if (!label.hidden) shown++
  }
  document.querySelector('#summary').textContent = shown
    ? shown + ' shown · ' + selected + ' selected'
    : 'No matches · ' + selected + ' selected'
  document.querySelector('#review').disabled = !selected
  document.querySelector('#all').hidden = Boolean(query) || selectedOnly.checked
}

function filter() {
  update()
  list.scrollTop = 0
}

search.addEventListener('input', filter)
selectedOnly.addEventListener('change', filter)
list.addEventListener('change', update)
window.addEventListener('pageshow', update)
update()
document.querySelector('#filters').hidden = false
