import styled, { keyframes } from 'styled-components';

const spin = keyframes`
    to { transform: rotate(360deg); }
`;

export const Header = styled.div`
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 18px;
    border-bottom: 1px solid ${({ theme }) => theme.colors.border.default};
`;

export const Title = styled.div`
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;

    span {
        display: block;
        margin-top: 2px;
        font-size: 10px;
        color: ${({ theme }) => theme.colors.text.tertiary};
        text-transform: uppercase;
        letter-spacing: 0.06em;
    }
`;

export const CategoryRow = styled.div`
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    margin-top: 2px;

    span {
        margin-top: 0;
    }

    > .node-config-documentation-link {
        width: 18px;
        height: 18px;
        flex: 0 0 18px;
        border-radius: 0;
        background: transparent;

        &:hover,
        &:focus-visible {
            background: transparent;
        }

        svg {
            width: 12px;
            height: 12px;
        }
    }
`;

export const TitleInput = styled.input`
    display: block;
    width: min(360px, 50vw);
    min-width: 120px;
    margin: -2px -4px 0;
    padding: 2px 4px;
    border-radius: ${({ theme }) => theme.radius.sm};
    border: 1px solid transparent;
    color: ${({ theme }) => theme.colors.text.primary};
    background: transparent;
    font-size: 15px;
    font-weight: 700;
    outline: none;

    &:hover:not(:disabled),
    &:focus:not(:disabled) {
        border-color: ${({ theme }) => theme.colors.border.default};
        background: ${({ theme }) => theme.colors.bg.primary};
    }

    &&:disabled {
        opacity: 1;
        border-color: transparent;
        background: transparent;
    }
`;

export const TitleIcon = styled.div<{ $color?: string }>`
    width: 40px;
    height: 40px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: ${({ theme }) => theme.radius.md};
    color: ${({ $color, theme }) => $color || theme.colors.accent.primary};
    background: ${({ $color, theme }) => ($color || theme.colors.accent.primary)}18;
    flex-shrink: 0;
`;

export const CloseButton = styled.button`
    color: ${({ theme }) => theme.colors.text.tertiary};
    cursor: pointer;

    &:hover {
        color: ${({ theme }) => theme.colors.text.primary};
    }
`;

export const SnippetBar = styled.div`
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 38px;
    padding: 6px 12px 6px 18px;
    border-bottom: 1px solid ${({ theme }) => theme.colors.border.default};
    color: ${({ theme }) => theme.colors.text.secondary};
    background: ${({ theme }) => theme.colors.bg.primary};

    > code {
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        font-size: 12px;
        font-weight: 600;
        color: ${({ theme }) => theme.colors.text.primary};
    }
`;

export const SnippetLabel = styled.span`
    flex-shrink: 0;
    font-size: 10px;
    font-weight: 800;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: ${({ theme }) => theme.colors.text.tertiary};
`;

export const CallSelect = styled.div`
    flex: 0 1 auto;
    min-width: 160px;
    max-width: 280px;
`;

export const SnippetVersion = styled.strong`
    flex-shrink: 0;
    padding: 1px 6px;
    border-radius: ${({ theme }) => theme.radius.sm};
    font-size: 11px;
    font-weight: 700;
    color: ${({ theme }) => theme.colors.accent.primary};
    background: ${({ theme }) => theme.colors.accent.primary}18;
`;

export const SnippetDraftBadge = styled.span`
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
    padding: 1px 6px;
    border-radius: ${({ theme }) => theme.radius.sm};
    font-size: 11px;
    font-weight: 700;
    color: ${({ theme }) => theme.colors.accent.warning};
    background: ${({ theme }) => theme.colors.accent.warning}22;
    border: 1px solid ${({ theme }) => theme.colors.accent.warning}55;
    cursor: help;
`;

export const SnippetActions = styled.div`
    display: flex;
    align-items: center;
    gap: 2px;
    margin-left: auto;
    flex-shrink: 0;
`;

export const SnippetAction = styled.button<{ $spinning?: boolean }>`
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border-radius: ${({ theme }) => theme.radius.sm};
    color: ${({ theme }) => theme.colors.text.tertiary};
    cursor: pointer;
    transition: color ${({ theme }) => theme.transition.fast}, background ${({ theme }) => theme.transition.fast};

    &:hover:not(:disabled),
    &:focus-visible {
        color: ${({ theme }) => theme.colors.text.primary};
        background: ${({ theme }) => theme.colors.bg.secondary};
    }

    &:disabled {
        cursor: default;
        opacity: 0.6;
    }

    svg {
        animation: ${({ $spinning }) => ($spinning ? spin : 'none')} 0.8s linear infinite;
    }
`;

export const CurrentSite = styled.a<{ $available: boolean }>`
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 38px;
    padding: 8px 18px;
    border-bottom: 1px solid ${({ theme }) => theme.colors.border.default};
    color: ${({ $available, theme }) => ($available ? theme.colors.accent.primary : theme.colors.text.tertiary)};
    background: ${({ $available, theme }) => ($available ? `${theme.colors.accent.primary}12` : theme.colors.bg.primary)};
    text-decoration: none;
    cursor: ${({ $available }) => ($available ? 'pointer' : 'default')};
    transition: color ${({ theme }) => theme.transition.fast}, background ${({ theme }) => theme.transition.fast};

    span {
        font-size: 10px;
        font-weight: 800;
        letter-spacing: 0.06em;
        text-transform: uppercase;
        color: ${({ theme }) => theme.colors.text.tertiary};
        flex-shrink: 0;
    }

    strong {
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        font-size: 12px;
        font-weight: 700;
    }

    &:hover {
        color: ${({ $available, theme }) => ($available ? theme.colors.accent.primary : theme.colors.text.tertiary)};
        background: ${({ $available, theme }) => ($available ? `${theme.colors.accent.primary}18` : theme.colors.bg.primary)};
    }
`;
