export function activeOutlineIndexForScroll(
  headingTops: readonly number[],
  activationLine: number,
): number | null {
  let activeIndex: number | null = null;

  for (const [index, headingTop] of headingTops.entries()) {
    if (headingTop > activationLine) break;
    activeIndex = index;
  }

  return activeIndex;
}
