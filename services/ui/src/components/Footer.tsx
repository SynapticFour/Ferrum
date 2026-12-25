export function Footer() {
  return (
    <footer className="border-t border-border mt-auto py-4 px-6">
      <div className="text-muted-foreground flex items-center justify-between text-xs">
        <span>
          Ferrum · © {new Date().getFullYear()}{' '}
          <a
            href="https://synapticfour.com"
            target="_blank"
            rel="noopener noreferrer"
            className="hover:text-foreground transition-colors"
          >
            Synaptic Four
          </a>
        </span>
        <span className="text-center hidden md:block">
          Precise tools for precise science
        </span>
        <span className="text-right">
          Made in Germany
        </span>
      </div>
    </footer>
  );
}
