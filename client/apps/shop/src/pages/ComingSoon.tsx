export function ComingSoon({ title, sprint }: { title: string; sprint: string }) {
  return (
    <>
      <header className="top">
        <h1 className="logo">{title}</h1>
      </header>
      <div className="state">이 화면은 {sprint}에서 만들어요.</div>
    </>
  );
}
