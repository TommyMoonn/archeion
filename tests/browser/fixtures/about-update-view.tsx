import { useEffect, useState } from "react";
import { AboutSurface } from "../../../src/features/about/AboutSurface";
import { aboutWindowShellClassName } from "../../../src/features/about/AboutLayout";
import { WindowFrame } from "../../../src/app/WindowFrame";
import { WindowTitlebar } from "../../../src/components/WindowTitlebar";
import { ABOUT_MAIN_CONTENT_ID } from "../../../src/components/SkipLink";
import { createUpdateToastFixture } from "./update-toast-backend";

export function AboutUpdateFixture() {
  const [fixture] = useState(() => createUpdateToastFixture());
  useEffect(() => {
    window.updateToastFixture = fixture;
    return () => {
      delete window.updateToastFixture;
      fixture.client.dispose();
    };
  }, [fixture]);
  return (
    <WindowFrame mode="about" titlebar={<WindowTitlebar canMaximize={false} utility />}>
      <main className={aboutWindowShellClassName} id={ABOUT_MAIN_CONTENT_ID} tabIndex={-1}>
        <AboutSurface updateClient={fixture.client} />
      </main>
    </WindowFrame>
  );
}
