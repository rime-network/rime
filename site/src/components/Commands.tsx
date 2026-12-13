import { useState } from 'react'

export default function Commands({ code }: { code: string }) {
  const [label, setLabel] = useState('Copy')
  async function copy() {
    try {
      await navigator.clipboard.writeText(code)
      setLabel('Copied')
    } catch {
      setLabel('Copy manually')
    }
  }

  return (
    <div className="commands">
      <div>
        <span>Shell</span>
        <button type="button" onClick={copy} onBlur={() => setLabel('Copy')} aria-live="polite">{label}</button>
      </div>
      <pre tabIndex={0}><code>{code}</code></pre>
    </div>
  )
}
