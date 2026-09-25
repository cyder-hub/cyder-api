import type { AccountingMode } from "../services/types/models";

export function requiresWallet(mode: AccountingMode): boolean {
  return mode === "WALLET_ONLY" || mode === "WALLET_AND_COST";
}

export function includesCost(mode: AccountingMode): boolean {
  return mode === "COST_ONLY" || mode === "WALLET_AND_COST";
}

export function accountingMode(wallet: boolean, cost: boolean): AccountingMode {
  return wallet
    ? cost ? "WALLET_AND_COST" : "WALLET_ONLY"
    : cost ? "COST_ONLY" : "VALUATION_ONLY";
}

export function withWallet(mode: AccountingMode, wallet: boolean): AccountingMode {
  return accountingMode(wallet, includesCost(mode));
}

export function withCost(mode: AccountingMode, cost: boolean): AccountingMode {
  return accountingMode(requiresWallet(mode), cost);
}
