export default function PageIntro({ label, title, intro }: { label: string; title: string; intro: string }) {
  return (
    <header className="page-intro">
      <span className="eyebrow">{label}</span>
      <h1>{title}</h1>
      <p>{intro}</p>
    </header>
  )
}
