import { Maintenance, StatusContent, useStatusPage } from "./status";

export default function Public() {
  const page = useStatusPage("/api/public/status");
  return (
    <div className="mx-auto flex min-h-dvh max-w-3xl flex-col px-4 py-8 sm:px-6 sm:py-14">
      <main className="flex-1 space-y-10">
        <StatusContent
          page={page}
          empty={
            <>
              <h1 className="text-3xl">Service status</h1>
              {page.data?.maintenance && <Maintenance message={page.data.maintenance} />}
              <p className="max-w-prose text-ink-2">
                No service is published yet. The administrator chooses which services are visible here from the
                dashboard.
              </p>
            </>
          }
        />
      </main>
      <footer className="mt-14 flex justify-between text-sm text-ink-2">
        <span>Refreshed every 30 seconds</span>
        <a href="/admin" className="underline underline-offset-4 hover:text-ink">
          Administration
        </a>
      </footer>
    </div>
  );
}
