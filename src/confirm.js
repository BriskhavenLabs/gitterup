// Keep the submitter enabled so the browser sends the explicit confirmation.
const status = document.querySelector('#checking')
document.addEventListener('submit', event => {
  if (status.textContent) {
    event.preventDefault()
    return
  }
  if (event.submitter?.name !== 'confirm') return
  const count = event.target.querySelectorAll('input[name=project]').length
  const what = count === 1 ? '1 project' : count + ' projects'
  status.textContent = 'Checking ' + what + ' on GitHub… Keep this tab open.'
  event.submitter.after(status)
  status.scrollIntoView({block: 'nearest'})
})

window.addEventListener('pageshow', () => { status.textContent = '' })

const copy = document.querySelector('#copy-check')
if (copy) {
  copy.hidden = false
  copy.addEventListener('click', async () => {
    const field = document.querySelector('textarea[aria-label="Starter check"]')
    const notice = document.querySelector('#copy-status')
    try {
      await navigator.clipboard.writeText(field.value)
      notice.textContent = 'Starter check copied.'
    } catch {
      field.focus()
      field.select()
      notice.textContent = 'Text selected. Choose Copy on your device.'
    }
  })
}
